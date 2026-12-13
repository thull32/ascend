//! The Go build cache and staticcheck's cache, which every Go job shares.
//!
//! Both caches trim themselves the same way (Go 1.27 `cmd/go/internal/cache`,
//! staticcheck's copy of it in `lintcmd/cache`): at most once a day, at the
//! end of a run, they delete entries unused for five days. That bounds
//! nothing by size: each distinct Go submission adds 75 to 200 KiB, kept for
//! five days. It also deletes the prepared entries in an image more than
//! five days old (their mtimes are the image's), so the first Go job in such
//! a container leaves the next ones compiling the standard library and the
//! blessed modules cold (6 s instead of 0.25 s for a net/http exercise).
//!
//! So the builder turns their trimming off, by keeping `trim.txt` (the time
//! of the last trim) recent, and does its own: entries that were not there
//! when the builder loaded are removed every [`TRIM_EVERY`] Go builds, while
//! no build runs. Each cache stays within its prepared contents plus what
//! that many builds add.
//!
//! One builder per workspace: a builder removes what others' jobs added.
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// Go builds between trims.
pub(crate) const TRIM_EVERY: usize = 32;

/// `trim.txt` is rewritten when older than this. Go skips its trim while
/// the recorded time is less than a day old and not more than an hour
/// ahead; staticcheck while it is less than a day old.
const TRIM_STAMP_REFRESH: Duration = Duration::from_secs(60 * 60);

/// What a trim removed.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CacheTrim {
    pub entries: usize,
    pub bytes: u64,
}

pub(crate) struct SharedCaches {
    dirs: Vec<PathBuf>,
    /// Per directory, the entries (`xx/<hash>-a`, `xx/<hash>-d`) present at load.
    baseline: Vec<HashSet<PathBuf>>,
    builds_since_trim: AtomicUsize,
}

impl SharedCaches {
    pub fn load(dirs: Vec<PathBuf>) -> Self {
        let baseline = dirs.iter().map(|dir| entries(dir).into_iter().map(|(name, _)| name).collect()).collect();
        let caches = Self { dirs, baseline, builds_since_trim: AtomicUsize::new(0) };
        caches.keep_own_trim_off();
        caches
    }

    /// Keeps the caches' own trimming from running (see the module docs).
    /// Called at load and before each Go build; writes at most hourly.
    pub fn keep_own_trim_off(&self) {
        let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
        for dir in &self.dirs {
            let path = dir.join("trim.txt");
            let recorded = std::fs::read_to_string(&path).ok().and_then(|s| s.trim().parse::<u64>().ok());
            if recorded.is_some_and(|t| t <= now && now - t < TRIM_STAMP_REFRESH.as_secs()) {
                continue;
            }
            // Replaced, never written in place: the tools read it while
            // other jobs run, and a torn read would start a trim.
            let staged = dir.join(format!(".trim.txt.{}", uuid::Uuid::new_v4().simple()));
            let written = std::fs::write(&staged, now.to_string()).and_then(|()| std::fs::rename(&staged, &path));
            if let Err(e) = written {
                let _ = std::fs::remove_file(&staged);
                tracing::warn!(error = %e, dir = %dir.display(), "could not stamp a Go cache's trim.txt");
            }
        }
    }

    /// Counts a finished Go build; true when a trim is due.
    pub fn build_done(&self) -> bool {
        let done = self.builds_since_trim.fetch_add(1, Ordering::Relaxed) + 1;
        done >= TRIM_EVERY
    }

    /// Removes the entries added since load. The caller makes sure no build
    /// runs meanwhile, so no tool is reading or writing an entry.
    pub fn trim(&self) -> CacheTrim {
        self.builds_since_trim.store(0, Ordering::Relaxed);
        let mut trimmed = CacheTrim::default();
        for (dir, baseline) in self.dirs.iter().zip(&self.baseline) {
            for (name, path) in entries(dir) {
                if baseline.contains(&name) {
                    continue;
                }
                let bytes = size(&path);
                let removed = if path.is_dir() { std::fs::remove_dir_all(&path) } else { std::fs::remove_file(&path) };
                match removed {
                    Ok(()) => {
                        trimmed.entries += 1;
                        trimmed.bytes += bytes;
                    }
                    Err(e) => tracing::warn!(error = %e, path = %path.display(), "could not remove a cache entry"),
                }
            }
        }
        trimmed
    }
}

/// A cache's entries: in the 256 `xx` subdirectories, names ending `-a`
/// (action) or `-d` (output; a directory for a cached executable), as the
/// tools' own trim counts them.
fn entries(dir: &Path) -> Vec<(PathBuf, PathBuf)> {
    let mut found = Vec::new();
    for shard in 0..=255u8 {
        let shard = format!("{shard:02x}");
        let Ok(read) = std::fs::read_dir(dir.join(&shard)) else { continue };
        for entry in read.flatten() {
            let name = entry.file_name();
            let text = name.to_string_lossy();
            if text.ends_with("-a") || text.ends_with("-d") {
                found.push((Path::new(&shard).join(&name), entry.path()));
            }
        }
    }
    found
}

fn size(path: &Path) -> u64 {
    let Ok(meta) = std::fs::symlink_metadata(path) else { return 0 };
    if !meta.is_dir() {
        return meta.len();
    }
    std::fs::read_dir(path).map_or(0, |read| read.flatten().map(|e| size(&e.path())).sum())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stamp(dir: &Path) -> u64 {
        std::fs::read_to_string(dir.join("trim.txt")).unwrap().trim().parse().unwrap()
    }

    #[test]
    fn keeps_the_tools_own_trim_off_and_removes_only_what_was_added() {
        let root = std::env::temp_dir().join(format!("ascend-caches-{}", uuid::Uuid::new_v4().simple()));
        let (go, sc) = (root.join("go"), root.join("sc"));
        for dir in [&go, &sc] {
            std::fs::create_dir_all(dir.join("0a")).unwrap();
            std::fs::write(dir.join("0a/prepared-a"), "1").unwrap();
            std::fs::write(dir.join("0a/prepared-d"), "11").unwrap();
            std::fs::write(dir.join("README"), "x").unwrap();
        }
        // Stale stamps, as in an image built long ago.
        std::fs::write(go.join("trim.txt"), "1000").unwrap();
        std::fs::write(sc.join("trim.txt"), "17").unwrap();
        std::fs::create_dir_all(go.join("ff/exe-d")).unwrap();
        std::fs::write(go.join("ff/exe-d/prog"), "baseline executable").unwrap();

        let caches = SharedCaches::load(vec![go.clone(), sc.clone()]);
        let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs();
        for dir in [&go, &sc] {
            assert!(now - stamp(dir) < 5, "trim.txt is stamped at load");
        }
        // Fresh stamps are left alone.
        std::fs::write(go.join("trim.txt"), (now - 60).to_string()).unwrap();
        caches.keep_own_trim_off();
        assert_eq!(stamp(&go), now - 60);

        // Jobs add entries, an executable directory among them.
        std::fs::create_dir_all(go.join("1b/new-d")).unwrap();
        std::fs::write(go.join("1b/new-d/prog"), "12345").unwrap();
        std::fs::write(go.join("0a/new-a"), "123").unwrap();
        std::fs::write(sc.join("0a/new-d"), "1234567").unwrap();
        std::fs::write(sc.join("0a/.renameio-tmp"), "not an entry").unwrap();
        assert!(!(1..TRIM_EVERY).any(|_| caches.build_done()));
        assert!(caches.build_done(), "due after TRIM_EVERY builds");

        assert_eq!(caches.trim(), CacheTrim { entries: 3, bytes: 15 });
        assert!(!go.join("1b/new-d").exists() && !go.join("0a/new-a").exists() && !sc.join("0a/new-d").exists());
        for dir in [&go, &sc] {
            assert!(dir.join("0a/prepared-a").exists() && dir.join("0a/prepared-d").exists());
            assert!(dir.join("README").exists() && dir.join("trim.txt").exists());
        }
        assert!(go.join("ff/exe-d/prog").exists());
        assert!(sc.join("0a/.renameio-tmp").exists(), "only entries are touched");
        assert!(!caches.build_done(), "the count restarts");
        std::fs::remove_dir_all(&root).unwrap();
    }
}

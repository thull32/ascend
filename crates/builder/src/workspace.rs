//! The prepared toolchain workspace (`scripts/builder-toolchains.sh DIR`):
//!
//! ```text
//! DIR/toolchains.env          where the toolchains are (KEY=VALUE lines)
//! DIR/rust/                   the blessed-crate template (crates/builder/toolchain/rust)
//! DIR/rust/clippy.toml        clippy's configuration for every job
//! DIR/rust/cargo-home/        the blessed crates' sources
//! DIR/rust/target/            their wasm32-wasip1 rlibs and host proc-macros
//! DIR/rust/metadata.json      `cargo metadata` of the template (which crates are direct)
//! DIR/rust/artifacts.jsonl    cargo's artifact messages: every library's path
//! ```
//!
//! Where cargo keeps the libraries under `target/` is not an interface (Cargo
//! 1.100 moved them from `<triple>/release/deps/` to a directory per unit),
//! so nothing here assumes it: the extern paths and the `-L dependency=`
//! directories both come from the artifact messages.
//!
//! ```text
//! DIR/go/template/            go.mod and go.sum every job starts from
//! DIR/go/mod/                 GOMODCACHE, read-only during jobs
//! DIR/go/cache/               GOCACHE, warm for wasip1/wasm; jobs write to it
//! DIR/go/staticcheck-cache/   staticcheck's cache; jobs write to it
//! DIR/bin/staticcheck         optional
//! DIR/jobs/                   one directory per running job (created here)
//! ```
use std::collections::HashMap;
use std::path::{Path, PathBuf};

use serde::Deserialize;

use crate::BuildError;
use crate::diagnostics::Scrubber;

pub(crate) struct Workspace {
    pub jobs: PathBuf,
    pub rust: RustToolchain,
    pub go: GoToolchain,
    pub scrub: Scrubber,
}

pub(crate) struct RustToolchain {
    pub clippy_driver: PathBuf,
    pub rustc: PathBuf,
    pub bin: PathBuf,
    /// Holds `clippy.toml`, so clippy never looks in the job's parents.
    pub conf_dir: PathBuf,
    /// `--extern name=path` for each blessed crate.
    pub externs: Vec<(String, PathBuf)>,
    /// `-L dependency=` directories: every directory cargo reported a library
    /// in, for the target and for the host (proc-macros and what they use).
    pub deps: Vec<PathBuf>,
}

pub(crate) struct GoToolchain {
    pub go: PathBuf,
    pub goroot: PathBuf,
    pub cache: PathBuf,
    pub modcache: PathBuf,
    pub go_mod: String,
    pub go_sum: String,
    pub staticcheck: Option<PathBuf>,
    pub staticcheck_cache: PathBuf,
}

fn missing(dir: &Path, what: impl std::fmt::Display) -> BuildError {
    tracing::warn!(dir = %dir.display(), "builder workspace: {what}");
    BuildError::Missing(dir.to_path_buf())
}

impl Workspace {
    pub fn load(dir: &Path) -> Result<Self, BuildError> {
        // Canonical, so it matches the paths tools print (they resolve `..`
        // and symlinks).
        let dir = std::fs::canonicalize(dir).map_err(|_| BuildError::Missing(dir.to_path_buf()))?;
        let env_file = dir.join("toolchains.env");
        let text = std::fs::read_to_string(&env_file).map_err(|_| missing(&dir, "no toolchains.env"))?;
        let vars = parse_env(&text);
        if let Some(differs) = unpinned(&vars) {
            tracing::warn!(dir = %dir.display(), "builder workspace: {differs}: learners' builds here may differ from production's");
        }
        let var = |key: &str| vars.get(key).map(PathBuf::from).ok_or_else(|| missing(&dir, format!("{key} unset")));
        let sysroot = var("RUST_SYSROOT")?;
        let goroot = var("GOROOT")?;
        // Paths cargo recorded are under the directory as it was when prepared.
        let prepared_at = vars.get("PREPARED_AT").map_or_else(|| dir.clone(), PathBuf::from);

        let rust_dir = dir.join("rust");
        let bin = sysroot.join("bin");
        let libraries = libraries(&dir, &prepared_at)?;
        let rust = RustToolchain {
            clippy_driver: bin.join("clippy-driver"),
            rustc: bin.join("rustc"),
            conf_dir: rust_dir.clone(),
            externs: libraries.externs,
            deps: libraries.search,
            bin,
        };
        for path in [&rust.clippy_driver, &rust.rustc, &rust.conf_dir.join("clippy.toml")]
            .into_iter()
            .chain(rust.deps.iter())
            .chain(rust.externs.iter().map(|(_, p)| p))
        {
            if !path.exists() {
                return Err(missing(&dir, format!("{} is missing", path.display())));
            }
        }

        let go_dir = dir.join("go");
        let template = go_dir.join("template");
        let read = |name: &str| {
            std::fs::read_to_string(template.join(name)).map_err(|_| missing(&dir, format!("go/template/{name}")))
        };
        let staticcheck = dir.join("bin").join("staticcheck");
        let go = GoToolchain {
            go: goroot.join("bin").join("go"),
            cache: go_dir.join("cache"),
            modcache: go_dir.join("mod"),
            go_mod: read("go.mod")?,
            go_sum: read("go.sum")?,
            staticcheck: staticcheck.is_file().then_some(staticcheck),
            staticcheck_cache: go_dir.join("staticcheck-cache"),
            goroot: goroot.clone(),
        };
        for path in [&go.go, &go.cache, &go.modcache] {
            if !path.exists() {
                return Err(missing(&dir, format!("{} is missing", path.display())));
            }
        }
        if go.staticcheck.is_none() {
            tracing::warn!(dir = %dir.display(), "staticcheck not installed: Go builds run go vet only");
        }

        let jobs = dir.join("jobs");
        std::fs::create_dir_all(&jobs)
            .map_err(|e| BuildError::Internal(format!("creating {}: {e}", jobs.display())))?;
        remove_stale_jobs(&jobs);

        let mut scrub = Scrubber::default();
        let registry = rust_dir.join("cargo-home").join("registry").join("src");
        if let Ok(entries) = std::fs::read_dir(&registry) {
            for entry in entries.flatten() {
                scrub.add(&entry.path(), "");
                if prepared_at != dir
                    && let Ok(rest) = entry.path().strip_prefix(&dir)
                {
                    scrub.add(&prepared_at.join(rest), "");
                }
            }
        }
        scrub.add_jobs(&jobs);
        if prepared_at != dir {
            scrub.add_jobs(&prepared_at.join("jobs"));
        }
        scrub.add(&go.modcache, "");
        scrub.add(&goroot, "$GOROOT");
        scrub.add(&sysroot, "$RUST_SYSROOT");
        scrub.add(&dir, "<builder>");
        scrub.add(&prepared_at, "<builder>");
        Ok(Self { jobs, rust, go, scrub })
    }
}

/// Removes job directories a process that died mid-build left behind. Only
/// old ones: another builder on the same workspace (tests, a second
/// replica on a shared volume) may be using the fresh ones.
fn remove_stale_jobs(jobs: &Path) {
    let stale = std::time::Duration::from_secs(3600);
    let Ok(entries) = std::fs::read_dir(jobs) else { return };
    for entry in entries.flatten() {
        let old = entry.metadata().and_then(|m| m.modified()).is_ok_and(|t| t.elapsed().is_ok_and(|age| age > stale));
        if old {
            let _ = std::fs::remove_dir_all(entry.path());
        }
    }
}

/// The toolchain versions learners' code is compiled with in production
/// (the image installs exactly these; `scripts/builder-toolchains.sh`
/// prepares with them).
pub(crate) const PINNED_RUST: &str = include_str!("../toolchain/rust-version");
pub(crate) const PINNED_GO: &str = include_str!("../toolchain/go-version");

/// What in a prepared workspace's `toolchains.env` is not the pinned
/// toolchains, if anything.
pub(crate) fn unpinned(vars: &HashMap<String, String>) -> Option<String> {
    let (rust, go) = (PINNED_RUST.trim(), PINNED_GO.trim());
    let mut differs = Vec::new();
    let rustc = vars.get("RUST_VERSION").map_or("", String::as_str);
    if rustc.split(' ').nth(1) != Some(rust) {
        differs.push(format!("prepared with `{rustc}`, not the pinned Rust {rust}"));
    }
    let goversion = vars.get("GO_VERSION").map_or("", String::as_str);
    if goversion.strip_prefix("go") != Some(go) {
        differs.push(format!("prepared with `{goversion}`, not the pinned Go {go}"));
    }
    (!differs.is_empty()).then(|| differs.join("; "))
}

fn parse_env(text: &str) -> HashMap<String, String> {
    text.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .filter_map(|l| l.split_once('='))
        .map(|(k, v)| (k.trim().to_string(), v.trim().to_string()))
        .filter(|(_, v)| !v.is_empty())
        .collect()
}

#[derive(Deserialize)]
struct Metadata {
    resolve: Resolve,
}

#[derive(Deserialize)]
struct Resolve {
    root: String,
    nodes: Vec<Node>,
}

#[derive(Deserialize)]
struct Node {
    id: String,
    deps: Vec<NodeDep>,
}

#[derive(Deserialize)]
struct NodeDep {
    /// The name the crate is used by (`http_body_util`).
    name: String,
    pkg: String,
}

#[derive(Deserialize)]
struct Artifact {
    reason: String,
    #[serde(default)]
    package_id: String,
    target: Option<ArtifactTarget>,
    #[serde(default)]
    filenames: Vec<String>,
}

#[derive(Deserialize)]
struct ArtifactTarget {
    kind: Vec<String>,
}

/// What jobs link against, from the template's metadata and cargo's
/// artifact messages.
#[derive(Debug, PartialEq)]
struct Libraries {
    /// The blessed crates: `--extern name=path`.
    externs: Vec<(String, PathBuf)>,
    /// `-L dependency=`: where rustc finds what the blessed crates use.
    search: Vec<PathBuf>,
}

/// The template's libraries, re-rooted under `dir` if the workspace moved
/// since it was prepared at `prepared_at`.
fn libraries(dir: &Path, prepared_at: &Path) -> Result<Libraries, BuildError> {
    let rust_dir = dir.join("rust");
    let metadata =
        std::fs::read_to_string(rust_dir.join("metadata.json")).map_err(|_| missing(dir, "rust/metadata.json"))?;
    let artifacts =
        std::fs::read_to_string(rust_dir.join("artifacts.jsonl")).map_err(|_| missing(dir, "rust/artifacts.jsonl"))?;
    let reroot =
        |path: &Path| path.strip_prefix(prepared_at).map_or_else(|_| path.to_path_buf(), |rest| dir.join(rest));
    parse_libraries(&metadata, &artifacts, reroot, is_wasm_rlib).map_err(|e| missing(dir, e))
}

/// The blessed crates are the template's direct dependencies (`cargo
/// metadata`), each matched to the library cargo built of it for the target:
/// the rlib whose code is WebAssembly, since a crate a build script or
/// proc-macro also uses is built for the host as well, and the path says
/// nothing reliable about which is which. A proc-macro has only its host
/// library.
fn parse_libraries(
    metadata: &str,
    artifacts: &str,
    reroot: impl Fn(&Path) -> PathBuf,
    is_target: impl Fn(&Path) -> bool,
) -> Result<Libraries, String> {
    let metadata: Metadata = serde_json::from_str(metadata).map_err(|e| format!("rust/metadata.json: {e}"))?;
    let root = metadata
        .resolve
        .nodes
        .iter()
        .find(|n| n.id == metadata.resolve.root)
        .ok_or("rust/metadata.json has no root package")?;
    let wanted: HashMap<&str, &str> = root.deps.iter().map(|d| (d.pkg.as_str(), d.name.as_str())).collect();
    let mut found: HashMap<&str, PathBuf> = HashMap::new();
    let mut search = std::collections::BTreeSet::new();
    for line in artifacts.lines().filter(|l| l.starts_with('{')) {
        let Ok(artifact) = serde_json::from_str::<Artifact>(line) else { continue };
        let kinds = artifact.target.map(|t| t.kind).unwrap_or_default();
        let library = kinds.iter().any(|k| matches!(k.as_str(), "lib" | "rlib" | "proc-macro"));
        if artifact.reason != "compiler-artifact" || !library || artifact.package_id == metadata.resolve.root {
            continue;
        }
        let files: Vec<PathBuf> = artifact.filenames.iter().map(|f| reroot(Path::new(f))).collect();
        search.extend(files.iter().filter_map(|f| f.parent()).map(Path::to_path_buf));
        let Some(name) = wanted.get(artifact.package_id.as_str()) else { continue };
        let lib = if kinds.iter().any(|k| k == "proc-macro") {
            files.into_iter().find(|f| f.extension().is_some_and(|e| e == "so"))
        } else {
            files.into_iter().find(|f| f.extension().is_some_and(|e| e == "rlib") && is_target(f))
        };
        if let Some(lib) = lib {
            found.insert(name, lib);
        }
    }
    let mut externs = Vec::new();
    for (_, name) in wanted {
        let path = found.remove(name).ok_or_else(|| format!("no library built for blessed crate `{name}`"))?;
        externs.push((name.to_string(), path));
    }
    externs.sort();
    Ok(Libraries { externs, search: search.into_iter().collect() })
}

/// Whether an rlib holds WebAssembly code: an `ar` archive with a member
/// that starts with the wasm magic (a host rlib's objects are ELF).
fn is_wasm_rlib(path: &Path) -> bool {
    use std::io::{Read, Seek, SeekFrom};
    let Ok(mut file) = std::fs::File::open(path) else { return false };
    let mut magic = [0u8; 8];
    if file.read_exact(&mut magic).is_err() || &magic != b"!<arch>\n" {
        return false;
    }
    let mut header = [0u8; 60];
    while file.read_exact(&mut header).is_ok() {
        let Some(size) = std::str::from_utf8(&header[48..58]).ok().and_then(|s| s.trim().parse::<u64>().ok()) else {
            return false;
        };
        let Ok(start) = file.stream_position() else { return false };
        let mut member = [0u8; 4];
        if size >= 4 && file.read_exact(&mut member).is_ok() && &member == b"\0asm" {
            return true;
        }
        // Members are padded to an even length.
        if file.seek(SeekFrom::Start(start + size + (size & 1))).is_err() {
            return false;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    const METADATA: &str = r#"{"packages":[],"resolve":{"root":"path+file:///t#builder-template@0.0.0","nodes":[
        {"id":"path+file:///t#builder-template@0.0.0","deps":[
            {"name":"http_body_util","pkg":"registry+https://github.com/rust-lang/crates.io-index#http-body-util@0.1.3","dep_kinds":[{"kind":null,"target":null}]},
            {"name":"serde","pkg":"registry+https://github.com/rust-lang/crates.io-index#serde@1.0.230","dep_kinds":[{"kind":null,"target":null}]},
            {"name":"serde_derive","pkg":"registry+https://github.com/rust-lang/crates.io-index#serde_derive@1.0.230","dep_kinds":[{"kind":null,"target":null}]}]},
        {"id":"registry+https://github.com/rust-lang/crates.io-index#serde@1.0.230","deps":[]}]}}"#;

    fn artifact(pkg: &str, kind: &str, files: &[&str]) -> String {
        let package_id = format!("registry+https://github.com/rust-lang/crates.io-index#{pkg}");
        serde_json::json!({"reason": "compiler-artifact", "package_id": package_id, "target": {"kind": [kind]}, "filenames": files})
            .to_string()
    }

    /// Cargo 1.100's layout (a directory per unit) and the earlier one
    /// (`<triple>/release/deps`) give the same answer; which rlib is the
    /// target's is decided by its contents, here by the `wasm` in the name.
    #[test]
    fn libraries_come_from_the_artifact_messages_whatever_the_layout() {
        for (target, host) in [
            ("/w/rust/target/wasm32-wasip1/release/deps", "/w/rust/target/release/deps"),
            ("/w/rust/target/wasm32-wasip1/release/build", "/w/rust/target/release/build"),
            ("/elsewhere/a", "/elsewhere/b"),
        ] {
            let artifacts = [
                // serde for the host too (a build script uses it), listed first.
                artifact("serde@1.0.230", "lib", &[&format!("{host}/serde/1/libserde-host.rlib"), &format!("{host}/serde/1/libserde-host.rmeta")]),
                artifact("serde@1.0.230", "lib", &[&format!("{target}/serde/2/libserde-wasm.rlib"), &format!("{target}/serde/2/libserde-wasm.rmeta")]),
                artifact("serde_derive@1.0.230", "proc-macro", &[&format!("{host}/serde_derive/3/libserde_derive-x.so")]),
                artifact("http-body-util@0.1.3", "lib", &[&format!("{target}/hbu/4/libhttp_body_util-wasm.rlib")]),
                // Not blessed, but rustc needs to find it.
                artifact("pin-project-lite@0.2.19", "lib", &[&format!("{target}/ppl/5/libpin_project_lite-wasm.rlib")]),
                // Build scripts and the template itself are not libraries jobs use.
                artifact("serde@1.0.230", "custom-build", &["/w/rust/target/release/build/serde-x/build_script_build"]),
                r#"{"reason":"compiler-artifact","package_id":"path+file:///t#builder-template@0.0.0","target":{"kind":["lib"]},"filenames":["/w/rust/target/wasm32-wasip1/release/libbuilder_template.rlib"]}"#.into(),
                r#"{"reason":"build-finished","success":true}"#.into(),
            ]
            .join("\n");
            let found =
                parse_libraries(METADATA, &artifacts, Path::to_path_buf, |p| p.to_string_lossy().contains("wasm"))
                    .unwrap();
            let p = |s: String| PathBuf::from(s);
            assert_eq!(
                found.externs,
                vec![
                    ("http_body_util".into(), p(format!("{target}/hbu/4/libhttp_body_util-wasm.rlib"))),
                    ("serde".into(), p(format!("{target}/serde/2/libserde-wasm.rlib"))),
                    ("serde_derive".into(), p(format!("{host}/serde_derive/3/libserde_derive-x.so"))),
                ]
            );
            let mut search = vec![
                p(format!("{host}/serde/1")),
                p(format!("{target}/serde/2")),
                p(format!("{host}/serde_derive/3")),
                p(format!("{target}/hbu/4")),
                p(format!("{target}/ppl/5")),
            ];
            search.sort();
            assert_eq!(found.search, search);
        }
    }

    #[test]
    fn a_moved_workspace_and_a_missing_crate() {
        let artifacts = [
            artifact("serde@1.0.230", "lib", &["/old/rust/target/x/libserde-wasm.rlib"]),
            artifact("serde_derive@1.0.230", "proc-macro", &["/old/rust/target/y/libserde_derive.so"]),
        ]
        .join("\n");
        let reroot = |p: &Path| p.strip_prefix("/old").map_or_else(|_| p.to_path_buf(), |r| Path::new("/new").join(r));
        // A blessed crate that was never built is a broken workspace.
        let err = parse_libraries(METADATA, &artifacts, reroot, |_| true).unwrap_err();
        assert!(err.contains("http_body_util"), "{err}");
        let artifacts =
            format!("{artifacts}\n{}", artifact("http-body-util@0.1.3", "lib", &["/old/rust/target/z/libhbu.rlib"]));
        let found = parse_libraries(METADATA, &artifacts, reroot, |_| true).unwrap();
        assert!(found.externs.iter().all(|(_, p)| p.starts_with("/new/rust/target")), "{found:?}");
        assert!(found.search.iter().all(|p| p.starts_with("/new/rust/target")), "{found:?}");
    }

    #[test]
    fn wasm_rlibs_are_told_from_host_ones_by_their_objects() {
        fn ar(members: &[(&str, &[u8])]) -> Vec<u8> {
            let mut out = b"!<arch>\n".to_vec();
            for (name, data) in members {
                out.extend(format!("{name:<16}{:<12}{:<6}{:<6}{:<8}{:<10}`\n", 0, 0, 0, 644, data.len()).into_bytes());
                out.extend_from_slice(data);
                if data.len() % 2 == 1 {
                    out.push(b'\n');
                }
            }
            out
        }
        let dir = std::env::temp_dir().join(format!("ascend-rlib-{}", uuid::Uuid::new_v4().simple()));
        std::fs::create_dir_all(&dir).unwrap();
        let cases: [(&str, Vec<u8>, bool); 4] = [
            ("wasm.rlib", ar(&[("lib.rmeta/", b"rust\0meta"), ("/0", b"\0asm\x01\0\0\0")]), true),
            ("host.rlib", ar(&[("lib.rmeta/", b"rust\0meta!"), ("/0", b"\x7fELF\x02\x01")]), false),
            ("odd.rlib", ar(&[("a.o/", b"\x7fELF\x02"), ("b.o/", b"\0asm\x01\0\0\0")]), true),
            ("junk.rlib", b"not an archive".to_vec(), false),
        ];
        for (name, bytes, wasm) in cases {
            std::fs::write(dir.join(name), bytes).unwrap();
            assert_eq!(is_wasm_rlib(&dir.join(name)), wasm, "{name}");
        }
        assert!(!is_wasm_rlib(&dir.join("absent.rlib")));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn pinned_versions() {
        let env = |rust: &str, go: &str| {
            parse_env(&format!("RUST_VERSION=rustc {rust} (abc 2026-01-01)\nGO_VERSION=go{go}\n"))
        };
        assert_eq!(unpinned(&env(PINNED_RUST.trim(), PINNED_GO.trim())), None);
        let both = unpinned(&env("1.0.0", "1.0")).unwrap();
        assert!(both.contains("rustc 1.0.0") && both.contains("go1.0"), "{both}");
        assert!(unpinned(&parse_env("")).is_some());
        // One line each, a version and nothing else.
        for pinned in [PINNED_RUST, PINNED_GO] {
            assert!(pinned.ends_with('\n') && !pinned.trim().contains(char::is_whitespace), "{pinned:?}");
            assert!(pinned.trim().split('.').all(|n| n.parse::<u32>().is_ok()), "{pinned:?}");
        }
    }

    #[test]
    fn env_file_lines() {
        let vars = parse_env("# comment\nRUST_SYSROOT=/r\n\nGOROOT = /g\nEMPTY=\n");
        assert_eq!(vars.get("RUST_SYSROOT").map(String::as_str), Some("/r"));
        assert_eq!(vars.get("GOROOT").map(String::as_str), Some("/g"));
        assert!(!vars.contains_key("EMPTY"));
    }
}

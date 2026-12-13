//! The prepared toolchain workspace (`scripts/builder-toolchains.sh DIR`):
//!
//! ```text
//! DIR/toolchains.env          where the toolchains are (KEY=VALUE lines)
//! DIR/rust/                   the blessed-crate template (crates/builder/toolchain/rust)
//! DIR/rust/clippy.toml        clippy's configuration for every job
//! DIR/rust/cargo-home/        the blessed crates' sources
//! DIR/rust/target/            their wasm32-wasip1 rlibs and host proc-macros
//! DIR/rust/metadata.json      `cargo metadata` of the template (which crates are direct)
//! DIR/rust/artifacts.jsonl    cargo's artifact messages (exact rlib paths)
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
    /// `-L dependency=` directories: the target's and the host's (proc-macros).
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

const TARGET: &str = "wasm32-wasip1";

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
        let var = |key: &str| vars.get(key).map(PathBuf::from).ok_or_else(|| missing(&dir, format!("{key} unset")));
        let sysroot = var("RUST_SYSROOT")?;
        let goroot = var("GOROOT")?;
        // Paths cargo recorded are under the directory as it was when prepared.
        let prepared_at = vars.get("PREPARED_AT").map_or_else(|| dir.clone(), PathBuf::from);

        let rust_dir = dir.join("rust");
        let bin = sysroot.join("bin");
        let rust = RustToolchain {
            clippy_driver: bin.join("clippy-driver"),
            rustc: bin.join("rustc"),
            conf_dir: rust_dir.clone(),
            externs: externs(&dir, &prepared_at)?,
            deps: vec![
                rust_dir.join("target").join(TARGET).join("release").join("deps"),
                rust_dir.join("target").join("release").join("deps"),
            ],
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
    #[serde(default)]
    filenames: Vec<String>,
}

/// The blessed crates and their libraries: the template's direct
/// dependencies (from `cargo metadata`), each matched to the library cargo
/// reported building for the wasm target.
fn externs(dir: &Path, prepared_at: &Path) -> Result<Vec<(String, PathBuf)>, BuildError> {
    let rust_dir = dir.join("rust");
    let metadata =
        std::fs::read_to_string(rust_dir.join("metadata.json")).map_err(|_| missing(dir, "rust/metadata.json"))?;
    let artifacts =
        std::fs::read_to_string(rust_dir.join("artifacts.jsonl")).map_err(|_| missing(dir, "rust/artifacts.jsonl"))?;
    let found = parse_externs(&metadata, &artifacts).map_err(|e| missing(dir, e))?;
    Ok(found
        .into_iter()
        .map(|(name, path)| {
            let path = path.strip_prefix(prepared_at).map_or_else(|_| path.clone(), |rest| dir.join(rest));
            (name, path)
        })
        .collect())
}

fn parse_externs(metadata: &str, artifacts: &str) -> Result<Vec<(String, PathBuf)>, String> {
    let metadata: Metadata = serde_json::from_str(metadata).map_err(|e| format!("rust/metadata.json: {e}"))?;
    let root = metadata
        .resolve
        .nodes
        .iter()
        .find(|n| n.id == metadata.resolve.root)
        .ok_or("rust/metadata.json has no root package")?;
    let wanted: HashMap<&str, &str> = root.deps.iter().map(|d| (d.pkg.as_str(), d.name.as_str())).collect();
    let mut found: HashMap<&str, PathBuf> = HashMap::new();
    for line in artifacts.lines().filter(|l| l.starts_with('{')) {
        let Ok(artifact) = serde_json::from_str::<Artifact>(line) else { continue };
        if artifact.reason != "compiler-artifact" {
            continue;
        }
        let Some(name) = wanted.get(artifact.package_id.as_str()) else { continue };
        // A blessed crate's library for the wasm target (not a host build of
        // the same crate for some proc-macro).
        let lib = artifact
            .filenames
            .iter()
            .find(|f| f.ends_with(".rlib") && f.contains(&format!("/{TARGET}/")))
            .or_else(|| artifact.filenames.iter().find(|f| f.ends_with(".so")));
        if let Some(lib) = lib {
            found.insert(name, PathBuf::from(lib));
        }
    }
    let mut externs = Vec::new();
    for (_, name) in wanted {
        let path = found.remove(name).ok_or_else(|| format!("no library built for blessed crate `{name}`"))?;
        externs.push((name.to_string(), path));
    }
    externs.sort();
    Ok(externs)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn externs_are_the_direct_dependencies_built_for_wasm() {
        let metadata = r#"{"packages":[],"resolve":{"root":"path+file:///t#builder-template@0.0.0","nodes":[
            {"id":"path+file:///t#builder-template@0.0.0","deps":[
                {"name":"http_body_util","pkg":"registry+https://github.com/rust-lang/crates.io-index#http-body-util@0.1.3","dep_kinds":[{"kind":null,"target":null}]},
                {"name":"serde","pkg":"registry+https://github.com/rust-lang/crates.io-index#serde@1.0.230","dep_kinds":[{"kind":null,"target":null}]}]},
            {"id":"registry+https://github.com/rust-lang/crates.io-index#serde@1.0.230","deps":[]}]}}"#;
        let artifacts = [
            r#"{"reason":"compiler-artifact","package_id":"registry+https://github.com/rust-lang/crates.io-index#serde@1.0.230","filenames":["/w/rust/target/release/deps/libserde-host.rlib","/w/rust/target/release/deps/libserde-host.rmeta"]}"#,
            r#"{"reason":"compiler-artifact","package_id":"registry+https://github.com/rust-lang/crates.io-index#serde@1.0.230","filenames":["/w/rust/target/wasm32-wasip1/release/deps/libserde-abc.rlib","/w/rust/target/wasm32-wasip1/release/deps/libserde-abc.rmeta"]}"#,
            r#"{"reason":"compiler-artifact","package_id":"registry+https://github.com/rust-lang/crates.io-index#http-body-util@0.1.3","filenames":["/w/rust/target/wasm32-wasip1/release/deps/libhttp_body_util-def.rlib"]}"#,
            r#"{"reason":"compiler-artifact","package_id":"registry+https://github.com/rust-lang/crates.io-index#pin-project-lite@0.2.19","filenames":["/w/rust/target/wasm32-wasip1/release/deps/libpin_project_lite-x.rlib"]}"#,
            r#"{"reason":"build-finished","success":true}"#,
        ]
        .join("\n");
        let externs = parse_externs(metadata, &artifacts).unwrap();
        assert_eq!(
            externs,
            vec![
                (
                    "http_body_util".into(),
                    PathBuf::from("/w/rust/target/wasm32-wasip1/release/deps/libhttp_body_util-def.rlib")
                ),
                ("serde".into(), PathBuf::from("/w/rust/target/wasm32-wasip1/release/deps/libserde-abc.rlib")),
            ]
        );
        // A blessed crate that was never built is a broken workspace.
        let err = parse_externs(metadata, artifacts.lines().nth(1).unwrap()).unwrap_err();
        assert!(err.contains("http_body_util"), "{err}");
    }

    #[test]
    fn env_file_lines() {
        let vars = parse_env("# comment\nRUST_SYSROOT=/r\n\nGOROOT = /g\nEMPTY=\n");
        assert_eq!(vars.get("RUST_SYSROOT").map(String::as_str), Some("/r"));
        assert_eq!(vars.get("GOROOT").map(String::as_str), Some("/g"));
        assert!(!vars.contains_key("EMPTY"));
    }
}

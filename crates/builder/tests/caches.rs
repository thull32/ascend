//! The shared Go caches stay at what the workspace was prepared with plus
//! what recent builds added. A test binary of its own: trimming removes
//! entries other builders' jobs in the same process could be using.
use std::path::{Path, PathBuf};

use ascend_builder::{BuildRequest, Builder, Language, Options};

fn dir() -> PathBuf {
    std::env::var("BUILDER_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../runtimes/builder"))
}

/// (bytes, files) under `dir`, `trim.txt` aside.
fn usage(dir: &Path) -> (u64, u64) {
    let (mut bytes, mut files) = (0, 0);
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        for entry in std::fs::read_dir(&d).unwrap().flatten() {
            let meta = entry.metadata().unwrap();
            if meta.is_dir() {
                stack.push(entry.path());
            } else if entry.file_name() != "trim.txt" {
                bytes += meta.len();
                files += 1;
            }
        }
    }
    (bytes, files)
}

const TESTS: &str = "package exercise\n\nimport \"testing\"\n\nfunc TestRun(t *testing.T) {\n\tif err := Run(); err != nil {\n\t\tt.Fatal(err)\n\t}\n}\n";

#[tokio::test]
async fn go_builds_add_to_the_shared_caches_and_a_trim_takes_it_back_out() {
    let b = match Builder::load(&dir(), Options { slots: 2, ..Options::default() }) {
        Ok(b) => b,
        Err(e) if std::env::var_os("BUILDER_REQUIRED").is_none() => return eprintln!("skipping: {e}"),
        Err(e) => panic!("{e}"),
    };
    let caches = [dir().join("go/cache"), dir().join("go/staticcheck-cache")];
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs();
    for cache in &caches {
        let stamp: u64 = std::fs::read_to_string(cache.join("trim.txt")).unwrap().trim().parse().unwrap();
        assert!(stamp <= now && now - stamp < 3600, "the tools' own trim is kept off");
    }
    let before: Vec<_> = caches.iter().map(|c| usage(c)).collect();

    for i in 0..3 {
        let source = format!(
            "package exercise\n\nimport \"golang.org/x/sync/errgroup\"\n\nfunc Run() error {{\n\tvar g errgroup.Group\n\tg.Go(func() error {{ return nil }})\n\treturn g.Wait()\n}}\n\n// {i} {}\n",
            std::process::id()
        );
        let req = BuildRequest { language: Language::Go, source, tests: TESTS.into(), lints: vec![] };
        let out = b.build(req).await.unwrap();
        assert!(out.wasm.is_some(), "{:?}", out.diagnostics);
    }
    let grown: Vec<_> = caches.iter().map(|c| usage(c)).collect();
    assert!(grown[0].0 > before[0].0 && grown[1].0 > before[1].0, "{before:?} -> {grown:?}");

    let trimmed = b.trim_caches().await.unwrap();
    assert!(trimmed.entries > 0 && trimmed.bytes > 0);
    let after: Vec<_> = caches.iter().map(|c| usage(c)).collect();
    assert_eq!(after, before, "back to what was there at load");
}

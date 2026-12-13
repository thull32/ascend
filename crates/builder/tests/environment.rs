//! A learner's code cannot see the builder's environment at compile time.
//! Its own test binary: it sets a variable on this process, which is only
//! sound while no other thread reads the environment.
use std::path::PathBuf;

use ascend_builder::{BuildRequest, Builder, Language, Options, Severity};

#[test]
fn the_builders_environment_is_not_visible_to_option_env() {
    // SAFETY: the only test in this binary, before any other thread starts.
    unsafe { std::env::set_var("ASCEND_BUILDER_CANARY", "secret-value") };
    let dir = std::env::var("BUILDER_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../runtimes/builder"));
    let builder = match Builder::load(&dir, Options::default()) {
        Ok(b) => b,
        Err(e) if std::env::var_os("BUILDER_REQUIRED").is_none() => {
            eprintln!("skipping: {e}");
            return;
        }
        Err(e) => panic!("{e}"),
    };
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    // Compile-time assertions: the build fails if the canary is visible, and
    // the control shows option_env! itself works (HOME is the job's).
    let source = "const _: () = assert!(option_env!(\"ASCEND_BUILDER_CANARY\").is_none(), \"canary visible\");\n\
                  const _: () = assert!(option_env!(\"HOME\").is_some(), \"no HOME\");\n\
                  pub fn add(a: i32, b: i32) -> i32 { a + b }\n";
    let tests = "#[test]\nfn adds() { assert_eq!(exercise::add(2, 3), 5); }\n";
    let out = runtime
        .block_on(builder.build(BuildRequest {
            language: Language::Rust,
            source: source.into(),
            tests: tests.into(),
            lints: vec![],
        }))
        .unwrap();
    assert!(out.diagnostics.iter().all(|d| d.severity != Severity::Error), "{:#?}", out.diagnostics);
    assert!(out.wasm.is_some());
}

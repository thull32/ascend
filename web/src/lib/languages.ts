// What the UI needs to know about each exercise language. Python and
// JavaScript/TypeScript run in a browser worker; Rust and Go are compiled and
// run only by the server, which also applies their lint and rule checks.

export const LANG_LABEL: Record<string, string> = {
  python: "Python",
  javascript: "JavaScript",
  typescript: "TypeScript",
  rust: "Rust",
  go: "Go",
};

export type ServerLanguage = "rust" | "go";

/** Languages with no browser runner: "Run tests" asks the server. */
export function isServerLanguage(lang: string): lang is ServerLanguage {
  return lang === "rust" || lang === "go";
}

/** File names as the compiler reports them, so the tabs match the diagnostics. */
export const PROGRAM_FILES: Record<ServerLanguage, { source: string; tests: string }> = {
  rust: { source: "src/lib.rs", tests: "tests/tests.rs" },
  go: { source: "exercise.go", tests: "exercise_test.go" },
};

/** The linters behind the "warnings must be clean" check, named for the learner. */
export const LINTERS: Record<ServerLanguage, string> = {
  rust: "rustc and clippy",
  go: "go vet and staticcheck",
};

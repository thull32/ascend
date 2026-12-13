# Ascend

Free learning platform taking mid-level engineers to senior at top-tier companies. Rust/Axum/SeaORM API
+ React SPA in one binary; curriculum is Markdown in `content/`. Architecture: `docs/ARCHITECTURE.md`.

## Commands

- `make db` Postgres on :5433 · `make web` build SPA · `make run` server on :8080 · `make check` everything CI runs
- API integration tests: `TEST_DATABASE_URL=postgres://ascend:ascend@localhost:5433/ascend_test cargo test -p ascend-api --test api`
- Content: `cargo run -q -p ascend-core --example validate_content -- ./content` (add `CONTENT_LENIENT=1` while authoring).
  Rust/Go lesson code blocks compile: `python3 scripts/check_code_blocks.py [lesson.md]` (`content/LANGUAGE_GUIDE.md`)
- Problems: `python3 scripts/validate_problems.py [content/problems/<slug>.md]` (structure only). Reference solutions
  (`solutions/`) are graded by the server sandbox: `cargo run -q -p ascend-api -- --grade-solutions [PREFIX]`
  (Rust/Go too, with `make builder` once; it also checks their starters fail)
- Rust/Go exercises: `content/LANGUAGE_GUIDE.md`. Learners' code compiles with the Rust and Go pinned in
  `crates/builder/toolchain/{rust,go}-version` (bumping them: `docs/RUNBOOK.md`). `make builder` prepares the
  toolchains with them (`runtimes/builder`);
  `python3 scripts/check_program_exercises.py` checks formatting and that each has a solution.
- Audio: scripts for listening live in `content/audio` (`content/AUDIO_GUIDE.md`). `python3 scripts/audio/check.py`
  (CI) flags a script stale when its lesson changes: review it, then `--fix-source`. Render, verify and publish with
  `uv run scripts/audio/{render,verify,publish}.py`.
- Problem walkthroughs: `scripts/safe_py.sh scripts/trace_solution.py content/problem-walkthroughs/<slug>.md --print` records the
  solution's run that the narration steps through (`content/AUDIO_GUIDE.md`). Re-run it when a solution's code changes.
- Quizzes: `make quizzes` after editing any quiz (canonical option order; CI checks it). `make minutes` after editing lesson prose.
- Web: `cd web && pnpm typecheck && pnpm test`; e2e: `make e2e` (needs a running server)
- Capstones (`capstones/`, Go and Rust `jobq`, outside the server build): `make capstones` runs `capstones/ci.sh` (CI) on `make db`'s server

## Rules

- `crates/core` must not depend on HTTP types. Routes stay thin; logic lives in services.
- Return `AppError` variants; map to HTTP only in `crates/api/src/error.rs`. Never leak internal errors.
- Migrations are append-only. Add a new one; never edit a shipped migration.
- Every mutating request from the browser goes through `web/src/lib/api.ts` (it adds the CSRF header).
- Content follows `content/CONTENT_GUIDE.md`. Quote YAML strings that contain `: `. Only use visualisation
  types/algorithms from the catalogue (implemented in `web/src/viz/families`).
- Run throwaway Python through `scripts/safe_py.sh` (memory/time limits). A runaway script once took the
  machine down.
- Secrets live in the environment (`.env` locally, Railway variables in production). Never commit them.

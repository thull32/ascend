// The exercise block with a mocked API: Rust and Go run only on the server
// (results, diagnostics, checks, errors, the test-file tab); Python still runs
// in the browser first.
import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { MemoryRouter } from "react-router";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { indentUnit } from "@codemirror/language";
import { diagnosticCount } from "@codemirror/lint";
import { EditorView, runScopeHandlers } from "@codemirror/view";
import type { Diagnostic, ExerciseSpec, GradedSubmission } from "../lib/types";

const mocks = vi.hoisted(() => ({
  post: vi.fn(),
  get: vi.fn(),
  user: { current: null as null | { id: string; preferred_language: string } },
  runTests: vi.fn(),
  warmRunner: vi.fn(),
  /** `/api/features`: whether this server can compile Rust and Go. */
  compiled: { current: true as boolean | undefined },
}));

vi.mock("../lib/api", async (orig) => {
  const actual = await orig<typeof import("../lib/api")>();
  return { ...actual, api: { ...actual.api, post: mocks.post, get: mocks.get } };
});
vi.mock("../lib/auth", () => ({ useAuth: () => ({ user: mocks.user.current }) }));
vi.mock("../lib/queries", () => ({
  useInvalidateProgress: () => () => {},
  useFeatures: () => ({ data: mocks.compiled.current === undefined ? undefined : { compiled_exercises: mocks.compiled.current } }),
}));
vi.mock("./CoachDock", () => ({ useCoachDock: () => ({ open: vi.fn() }) }));
vi.mock("../runner", () => ({
  runTests: mocks.runTests,
  warmRunner: mocks.warmRunner,
  onRunnerStatus: () => () => {},
}));

import ExerciseBlock from "./Exercise";
import { ApiError } from "../lib/api";

const RUST_STARTER = "pub fn add(a: i32, b: i32) -> i32 {\n    let unused = 1;\n    a - b\n}\n";
const RUST_TESTS = "use exercise::*;\n\n#[test]\nfn adds_small_numbers() {\n    assert_eq!(add(1, 2), 3);\n}\n";

function rustSpec(extra: Partial<ExerciseSpec> = {}): ExerciseSpec {
  return {
    id: "add",
    title: "Add",
    prompt: "Add two numbers.",
    languages: ["rust"],
    entry: "",
    starter: { rust: RUST_STARTER },
    tests: [],
    hints: ["Use +."],
    time_limit_ms: 3000,
    test_file: { rust: RUST_TESTS },
    test_names: { rust: ["adds_small_numbers", "adds_negatives"] },
    ...extra,
  };
}

function graded(over: Partial<GradedSubmission> = {}): GradedSubmission {
  return {
    id: "s1",
    target_kind: "exercise",
    target_slug: "lesson#add",
    language: "rust",
    code: RUST_STARTER,
    passed: true,
    passed_count: 3,
    total_count: 3,
    runtime_ms: 12,
    results: null,
    created_at: new Date().toISOString(),
    compile_error: null,
    tests: [
      { index: 0, passed: true, error: null, ms: 1.2, name: "adds_small_numbers", output: "" },
      { index: 1, passed: true, error: null, ms: 0.8, name: "adds_negatives", output: "" },
    ],
    diagnostics: [],
    checks: [{ id: "lint", passed: true, message: "No warnings." }],
    ...over,
  };
}

const E0308: Diagnostic = {
  severity: "error",
  file: "source",
  line: 3,
  column: 5,
  end_line: 3,
  end_column: 10,
  code: "E0308",
  message: "mismatched types",
  rendered: "error[E0308]: mismatched types\n --> src/lib.rs:3:5\n  |\n3 |     a - b\n  |     ^^^^^ expected `i32`, found `()`",
};
const UNUSED: Diagnostic = {
  severity: "warning",
  file: "source",
  line: 2,
  column: 9,
  end_line: 2,
  end_column: 15,
  code: "unused_variables",
  message: "unused variable: `unused`",
  rendered: "warning: unused variable: `unused`\n --> src/lib.rs:2:9\n  |\n2 |     let unused = 1;\n  |         ^^^^^^ help: if this is intentional, prefix it with an underscore: `_unused`",
};

function renderExercise(spec: ExerciseSpec) {
  const qc = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  return render(
    <QueryClientProvider client={qc}>
      <MemoryRouter initialEntries={["/lessons/lesson"]}>
        <ExerciseBlock source={JSON.stringify(spec)} lessonSlug="lesson" />
      </MemoryRouter>
    </QueryClientProvider>,
  );
}

/** The CodeMirror view inside an element (a tab panel, say). */
function viewIn(el: HTMLElement): EditorView {
  const dom = el.querySelector<HTMLElement>(".cm-editor");
  const view = dom && EditorView.findFromDOM(dom);
  if (!view) throw new Error("no editor");
  return view;
}

const sourcePanel = () => document.querySelector<HTMLElement>("[role=tabpanel][id$='-source']")!;
const testsPanel = () => document.querySelector<HTMLElement>("[data-testid=test-file]")!;

// jsdom does no layout; CodeMirror measures text through ranges.
const noRects = () => Object.assign([], { item: () => null }) as unknown as DOMRectList;
Range.prototype.getClientRects ??= noRects;
Range.prototype.getBoundingClientRect ??= () => new DOMRect();

async function run() {
  fireEvent.click(await screen.findByTestId("run-tests"));
  return screen.findByTestId("results");
}

beforeEach(() => {
  localStorage.clear();
  mocks.post.mockReset();
  mocks.get.mockReset().mockResolvedValue([]);
  mocks.runTests.mockReset();
  mocks.warmRunner.mockReset();
  mocks.user.current = { id: "u1", preferred_language: "python" };
  mocks.compiled.current = true;
});
afterEach(cleanup);

describe("Rust exercise (server-run)", () => {
  it("runs on the server and shows a passing result", async () => {
    let reply!: (g: GradedSubmission) => void;
    mocks.post.mockReturnValue(new Promise((r) => (reply = r)));
    renderExercise(rustSpec());
    expect(screen.getByText(/2 tests · 3s limit per test · runs on the server/)).toBeTruthy();
    fireEvent.click(screen.getByTestId("run-tests"));
    expect((await screen.findByTestId("server-running")).textContent).toContain("Compiling and running on the server");
    await act(async () => reply(graded()));

    const results = await screen.findByTestId("results");
    expect(mocks.post).toHaveBeenCalledWith("/submissions", { target_kind: "exercise", target_slug: "lesson#add", language: "rust", code: RUST_STARTER });
    expect(mocks.runTests).not.toHaveBeenCalled();
    expect(mocks.warmRunner).not.toHaveBeenCalled();
    expect(results.textContent).toContain("3 / 3 passed");
    expect(within(results).getByTestId("server-verdict").textContent).toMatch(/Solved/);
    const rows = within(results).getAllByTestId("test-row");
    expect(rows.map((r) => r.textContent)).toEqual([expect.stringContaining("adds_small_numbers"), expect.stringContaining("adds_negatives")]);
    const check = within(results).getByTestId("check-row");
    expect(check.getAttribute("data-check")).toBe("lint");
    expect(check.textContent).toContain("Compiler and linter warnings");
    expect(within(results).queryByTestId("diagnostics")).toBeNull();
  });

  it("shows a compile error's diagnostics verbatim, jumps to them and marks the editor", async () => {
    mocks.post.mockResolvedValue(
      graded({
        passed: false,
        passed_count: 0,
        total_count: 3,
        compile_error: E0308.rendered,
        tests: [
          { index: 0, passed: false, error: null, ms: null, name: "adds_small_numbers", output: null },
          { index: 1, passed: false, error: null, ms: null, name: "adds_negatives", output: null },
        ],
        diagnostics: [UNUSED, E0308],
        checks: [{ id: "lint", passed: false, message: "The code does not compile." }],
      }),
    );
    renderExercise(rustSpec());
    const results = await run();
    expect(results.textContent).toContain("0 / 3 passed");
    expect(within(results).getByTestId("server-verdict").textContent).toBe("Attempt saved.");
    const diags = within(results).getByTestId("diagnostics");
    const items = within(diags).getAllByTestId("diagnostic");
    // Errors first; each kind marked so it can be styled apart.
    expect(items.map((i) => i.getAttribute("data-severity"))).toEqual(["error", "warning"]);
    expect(items[0]!.querySelector("pre")!.textContent).toBe(E0308.rendered);
    expect(items[0]!.textContent).toContain("src/lib.rs:3:5");
    expect(within(results).getByTestId("tests-not-run").textContent).toContain("None of the 2 tests ran");

    const view = viewIn(sourcePanel());
    await waitFor(() => expect(diagnosticCount(view.state)).toBe(2));
    fireEvent.click(within(items[0]!).getByTestId("diagnostic-goto"));
    const line3 = view.state.doc.line(3);
    expect(view.state.selection.main.head).toBe(line3.from + 4);
    fireEvent.click(within(items[1]!).getByTestId("diagnostic-goto"));
    expect(view.state.selection.main.head).toBe(view.state.doc.line(2).from + 8);

    // Editing the code clears the markers; the panel stays.
    act(() => view.dispatch({ changes: { from: line3.from + 6, to: line3.from + 7, insert: "+" } }));
    await waitFor(() => expect(diagnosticCount(view.state)).toBe(0));
    expect(screen.getByTestId("diagnostics")).toBeTruthy();
  });

  it("shows a failing test's output when expanded", async () => {
    mocks.post.mockResolvedValue(
      graded({
        passed: false,
        passed_count: 2,
        total_count: 3,
        tests: [
          { index: 0, passed: false, error: null, ms: 0.4, name: "adds_small_numbers", output: "thread 'adds_small_numbers' panicked at tests/tests.rs:5:5:\nassertion `left == right` failed\n  left: -1\n right: 3" },
          { index: 1, passed: true, error: null, ms: 0.3, name: "adds_negatives", output: "" },
        ],
      }),
    );
    renderExercise(rustSpec());
    const results = await run();
    const [failing, passing] = within(results).getAllByTestId("test-row");
    expect(failing!.textContent).not.toContain("assertion");
    const toggle = within(failing!).getByRole("button");
    expect(toggle.getAttribute("aria-expanded")).toBe("false");
    fireEvent.click(toggle);
    expect(toggle.getAttribute("aria-expanded")).toBe("true");
    expect(failing!.querySelector("pre")!.textContent).toContain("left: -1\n right: 3");
    // Nothing to show for a passing test with no output.
    expect((within(passing!).getByRole("button") as HTMLButtonElement).disabled).toBe(true);
  });

  it("fails on the lint check while every test passes", async () => {
    mocks.post.mockResolvedValue(
      graded({
        passed: false,
        passed_count: 2,
        total_count: 3,
        diagnostics: [UNUSED],
        checks: [{ id: "lint", passed: false, message: "1 warning in src/lib.rs: fix it to pass." }],
      }),
    );
    renderExercise(rustSpec());
    const results = await run();
    expect(results.textContent).toContain("2 / 3 passed");
    expect(within(results).getAllByTestId("test-row")).toHaveLength(2);
    const check = within(results).getByTestId("check-row");
    expect(check.textContent).toContain("Compiler and linter warnings");
    expect(check.textContent).toContain("1 warning in src/lib.rs");
    expect(check.className).toContain("border-danger");
    const diag = within(results).getByTestId("diagnostic");
    expect(diag.getAttribute("data-severity")).toBe("warning");
    expect(diag.querySelector("pre")!.textContent).toBe(UNUSED.rendered);
  });

  it("lists forbid rules before running and reports the check", async () => {
    const forbid = [{ pattern: "\\.clone\\(\\)", message: "Solve this without cloning: borrow instead." }];
    mocks.post.mockResolvedValue(
      graded({
        passed: false,
        passed_count: 3,
        total_count: 4,
        checks: [
          { id: "lint", passed: true, message: "No warnings." },
          { id: "forbid", passed: false, message: "Line 2: Solve this without cloning: borrow instead." },
        ],
      }),
    );
    renderExercise(rustSpec({ forbid, lints: ["clippy::unwrap_used"] }));
    const rules = screen.getByTestId("exercise-rules");
    expect(within(rules).getByTestId("forbid-rules").textContent).toContain("Solve this without cloning: borrow instead.");
    expect(rules.textContent).toContain("clippy::unwrap_used");
    const results = await run();
    const checks = within(results).getAllByTestId("check-row");
    expect(checks.map((c) => c.getAttribute("data-check"))).toEqual(["lint", "forbid"]);
    expect(checks[1]!.textContent).toContain("Rules for this exercise");
    expect(checks[1]!.textContent).toContain("Line 2: Solve this without cloning");
  });

  it("asks signed-out learners to sign in instead of running, and still shows the code and tests", async () => {
    mocks.user.current = null;
    renderExercise(rustSpec());
    const prompt = screen.getByTestId("sign-in-to-run");
    expect(within(prompt).getByRole("link", { name: "Sign in" }).getAttribute("href")).toBe("/login");
    expect((screen.getByTestId("run-tests") as HTMLButtonElement).disabled).toBe(true);
    expect(screen.getByTestId("test-file-tab")).toBeTruthy();
    expect(viewIn(sourcePanel()).state.doc.toString()).toBe(RUST_STARTER);
    expect(screen.queryByTestId("past-attempts")).toBeNull();
    expect(mocks.post).not.toHaveBeenCalled();
  });

  it("says before any code is written when the server cannot compile Rust and Go", async () => {
    mocks.compiled.current = false;
    renderExercise(rustSpec());
    const notice = screen.getByTestId("compiled-unavailable");
    expect(notice.textContent).toContain("Rust exercises cannot be run on this server");
    expect((screen.getByTestId("run-tests") as HTMLButtonElement).disabled).toBe(true);
    // The editor and the tests stay.
    expect(viewIn(sourcePanel()).state.doc.toString()).toBe(RUST_STARTER);
    expect(screen.getByTestId("test-file-tab")).toBeTruthy();
    expect(screen.queryByTestId("sign-in-to-run")).toBeNull();
    // Until the features are known, nothing is claimed.
    cleanup();
    mocks.compiled.current = undefined;
    renderExercise(rustSpec());
    expect(screen.queryByTestId("compiled-unavailable")).toBeNull();
    expect((screen.getByTestId("run-tests") as HTMLButtonElement).disabled).toBe(false);
  });

  it("shows the server's message on 503", async () => {
    mocks.post.mockRejectedValue(new ApiError(503, "unavailable", "Rust and Go grading is not set up on this server"));
    renderExercise(rustSpec());
    fireEvent.click(screen.getByTestId("run-tests"));
    const err = await screen.findByTestId("run-error");
    expect(err.textContent).toBe("Rust and Go grading is not set up on this server. Nothing was recorded.");
    expect(screen.queryByTestId("results")).toBeNull();
  });

  it("explains a 503 with no message, and a 429", async () => {
    mocks.post.mockRejectedValueOnce(new ApiError(503, "http_error", "HTTP 503"));
    renderExercise(rustSpec());
    fireEvent.click(screen.getByTestId("run-tests"));
    const err = await screen.findByTestId("run-error");
    expect(err.textContent).toMatch(/runners are busy, or Rust and Go are not set up on this server\. Nothing was recorded\. Try again in a moment\./);

    mocks.post.mockRejectedValueOnce(new ApiError(429, "rate_limited", "too many requests", 30));
    fireEvent.click(screen.getByTestId("run-tests"));
    await waitFor(() => expect(screen.getByTestId("run-error").textContent).toMatch(/Wait 30 s and run again\. Nothing was recorded\./));
  });

  it("switches between the learner's file and the read-only test file", async () => {
    renderExercise(rustSpec());
    const sourceTab = screen.getByTestId("source-file-tab");
    const testTab = screen.getByTestId("test-file-tab");
    expect(sourceTab.textContent).toBe("src/lib.rs");
    expect(testTab.textContent).toContain("tests/tests.rs");
    expect(sourceTab.getAttribute("aria-selected")).toBe("true");
    expect(testsPanel().hidden).toBe(true);

    fireEvent.click(testTab);
    expect(testTab.getAttribute("aria-selected")).toBe("true");
    expect(sourceTab.getAttribute("aria-selected")).toBe("false");
    expect(testsPanel().hidden).toBe(false);
    expect(sourcePanel().hidden).toBe(true);
    const tests = viewIn(testsPanel());
    expect(tests.state.doc.toString()).toBe(RUST_TESTS);
    expect(tests.state.readOnly).toBe(true);
    // Rust indents with four spaces.
    expect(viewIn(sourcePanel()).state.facet(indentUnit)).toBe("    ");

    fireEvent.click(sourceTab);
    expect(sourcePanel().hidden).toBe(false);
  });

  it("names Go's files and indents Go with tabs", async () => {
    renderExercise(
      rustSpec({
        languages: ["go"],
        starter: { go: "package exercise\n\nfunc Add(a, b int) int {\n\treturn a - b\n}\n" },
        test_file: { go: "package exercise\n\nimport \"testing\"\n\nfunc TestAdd(t *testing.T) {}\n" },
        test_names: { go: ["TestAdd"] },
      }),
    );
    expect(screen.getByTestId("source-file-tab").textContent).toBe("exercise.go");
    expect(screen.getByTestId("test-file-tab").textContent).toContain("exercise_test.go");
    const view = viewIn(sourcePanel());
    expect(view.state.facet(indentUnit)).toBe("\t");
    // Tab inserts a tab at the cursor (gofmt style), not spaces.
    const at = view.state.doc.line(3).from + 4; // after "func"
    act(() => view.dispatch({ selection: { anchor: at } }));
    act(() => void runScopeHandlers(view, new KeyboardEvent("keydown", { key: "Tab" }), "editor"));
    expect(view.state.doc.line(3).text).toBe("func\t Add(a, b int) int {");
    expect(screen.getByTestId("exercise-rules").textContent).toContain("go vet and staticcheck");
  });
});

describe("Python exercise (browser runner)", () => {
  it("still runs locally first, then records on the server", async () => {
    mocks.runTests.mockResolvedValue({ id: 1, kind: "run", totalMs: 3, results: [{ index: 0, passed: true, args: [1, 2], expected: 3, actual: 3, ms: 0.1 }] });
    mocks.post.mockResolvedValue({ ...graded(), language: "python", total_count: 1, passed_count: 1, diagnostics: [], checks: [] });
    renderExercise({
      id: "add",
      title: "Add",
      prompt: "Add.",
      languages: ["python"],
      entry: "add",
      starter: { python: "def add(a, b):\n    return a + b\n" },
      tests: [{ args: [1, 2], expected: 3 }],
      hints: [],
      time_limit_ms: 2000,
    });
    expect(mocks.warmRunner).toHaveBeenCalledWith("python");
    expect(screen.queryByRole("tablist")).toBeNull();
    expect(screen.queryByTestId("exercise-rules")).toBeNull();
    expect(screen.queryByTestId("sign-in-to-run")).toBeNull();
    expect(screen.getByText("1 tests · 2s limit")).toBeTruthy();
    const results = await run();
    expect(mocks.runTests).toHaveBeenCalledWith("python", "def add(a, b):\n    return a + b\n", "add", [{ args: [1, 2], expected: 3 }], 2000);
    expect(results.textContent).toContain("1 / 1 passed");
    await waitFor(() => expect(within(results).getByTestId("server-verdict").textContent).toMatch(/Solved: the server's check passed all 1 tests/));
    expect(mocks.post).toHaveBeenCalledWith("/submissions", expect.objectContaining({ language: "python", target_slug: "lesson#add" }));
  });
});

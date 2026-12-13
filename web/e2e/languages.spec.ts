// Rust and Go exercises end to end: the server compiles the learner's file
// with the exercise's tests, runs each test and applies the checks. Needs a
// server with the builder set up (`/api/features` reports
// `compiled_exercises`); against one without, every test here skips.
import { readFileSync } from "node:fs";
import { expect, test, type Locator, type Page } from "@playwright/test";
import { register } from "./helpers";

const solution = (path: string) => readFileSync(new URL(`../../solutions/exercises/${path}`, import.meta.url), "utf8");

/** A first build on a cold server compiles the crates; later ones are quicker. */
const RUN_TIMEOUT = 120_000;

test.beforeEach(async ({ request }) => {
  const res = await request.get("/api/features");
  expect(res.ok()).toBe(true);
  const features = (await res.json()) as { compiled_exercises?: boolean };
  test.skip(!features.compiled_exercises, "This server cannot compile Rust and Go (GET /api/features reports compiled_exercises: false)");
});

/** The learner's file: the first tab panel's editor (the test file is the second). */
const sourceEditor = (exercise: Locator) => exercise.locator("[role=tabpanel]").first().locator(".cm-content");

async function replaceCode(page: Page, exercise: Locator, code: string) {
  await sourceEditor(exercise).click();
  await page.keyboard.press("ControlOrMeta+A");
  await page.keyboard.press("Delete");
  // insertText is one input event, so bracket auto-closing and auto-indent do not interfere.
  await page.keyboard.insertText(code);
}

/** Runs the exercise on the server and returns its results panel once the run has finished. */
async function runOnServer(page: Page, exercise: Locator) {
  // Wait for this run's reply, so a previous run's results are never read as this one's.
  const graded = page.waitForResponse((r) => r.request().method() === "POST" && new URL(r.url()).pathname === "/api/submissions", { timeout: RUN_TIMEOUT });
  await exercise.getByTestId("run-tests").click();
  expect((await graded).status()).toBe(200);
  const results = exercise.getByTestId("results");
  await expect(results).toBeVisible({ timeout: RUN_TIMEOUT });
  return results;
}

test.describe("Rust and Go exercises", () => {
  test("signed out: a Rust exercise asks to sign in, and its tests are readable", async ({ page }) => {
    await page.goto("/learn/rust/errors-and-types/errors-as-values");
    const exercise = page.getByTestId("exercise").first();
    await exercise.scrollIntoViewIfNeeded();
    await expect(exercise.getByTestId("sign-in-to-run")).toContainText("Sign in");
    await expect(exercise.getByTestId("run-tests")).toBeDisabled();
    await exercise.getByTestId("test-file-tab").click();
    const tests = exercise.getByTestId("test-file");
    await expect(tests).toBeVisible();
    await expect(tests.locator(".cm-content")).toContainText("#[test]");
  });

  test("enrol in Rust, then solve Rust and Go exercises on the server", async ({ page }) => {
    test.setTimeout(8 * 60_000);
    await register(page);

    // Enrol from the track page, and see it on the roadmap.
    await page.goto("/learn/rust");
    const note = page.getByTestId("elective-note");
    await note.getByRole("button", { name: "Enrol" }).click();
    await expect(note.getByText("Enrolled", { exact: true })).toBeVisible();
    await expect(note.getByRole("button", { name: "Leave" })).toBeEnabled();
    await page.goto("/roadmap");
    const row = page.getByTestId("roadmap-elective").filter({ has: page.getByRole("link", { name: "Rust, Idiomatically" }) });
    await expect(row.getByText("Enrolled", { exact: true })).toBeVisible();
    await expect(row.getByRole("button", { name: "Leave" })).toBeVisible();

    // Rust, "Fix it": the starter does not compile.
    await page.goto("/learn/rust/errors-and-types/errors-as-values");
    const fix = page.getByTestId("exercise").nth(0);
    await fix.scrollIntoViewIfNeeded();
    let results = await runOnServer(page, fix);
    await expect(results.getByTestId("program-verdict")).toHaveText("Does not compile");
    await expect(results.getByTestId("diagnostics")).toContainText("E0277");
    await expect(results.getByTestId("tests-not-run")).toBeVisible();

    // The reference solution solves it.
    await replaceCode(page, fix, solution("rust/errors-and-types/errors-as-values/convert-errors-on-purpose.rs"));
    results = await runOnServer(page, fix);
    await expect(results.getByTestId("program-verdict")).toHaveText("Solved");
    await expect(results.getByTestId("program-counts")).toHaveText(/^Tests (\d+) \/ \1 · Checks (\d+) \/ \2$/);
    await expect(results.getByTestId("server-verdict")).toHaveText("Saved to your progress.");

    // Rust, "Make it idiomatic": the starter passes every test and fails the lint check.
    const idiomatic = page.getByTestId("exercise").nth(1);
    await idiomatic.scrollIntoViewIfNeeded();
    results = await runOnServer(page, idiomatic);
    await expect(results.getByTestId("program-verdict")).toHaveText(/^Not solved: every test passes, but (a check fails|\d+ checks fail)$/);
    await expect(results.getByTestId("program-counts")).toHaveText(/^Tests (\d+) \/ \1 · Checks /);
    await expect(results.getByTestId("test-row").first()).toBeVisible();
    for (const row of await results.getByTestId("test-row").all()) await expect(row.locator(".text-success")).toBeVisible();
    await expect(results.locator('[data-testid="check-row"][data-check="lint"]')).toHaveClass(/border-danger/);

    // Go, "Fix it": the starter leaves goroutines blocked, and the tests say so.
    await page.goto("/learn/go/concurrency/goroutine-lifetimes");
    const fan = page.getByTestId("exercise").nth(0);
    await fan.scrollIntoViewIfNeeded();
    results = await runOnServer(page, fan);
    await expect(results.getByTestId("program-verdict")).toHaveText(/^Not solved: (1 test fails|\d+ tests fail)$/);
    const failing = results.getByTestId("test-row").filter({ has: page.locator(".text-danger") });
    await expect(failing.first()).toBeVisible();
    // A failing test's output shows when it is expanded.
    for (const row of await failing.all()) await row.getByRole("button").click();
    await expect(results).toContainText("goroutines still blocked");

    await replaceCode(page, fan, solution("go/concurrency/goroutine-lifetimes/first-healthy-replica.go"));
    results = await runOnServer(page, fan);
    await expect(results.getByTestId("program-verdict")).toHaveText("Solved");
    await expect(results.getByTestId("program-counts")).toHaveText(/^Tests (\d+) \/ \1 · Checks (\d+) \/ \2$/);

    // Go, "Make it idiomatic": the starter passes every test and fails a check.
    const refresher = page.getByTestId("exercise").nth(1);
    await refresher.scrollIntoViewIfNeeded();
    results = await runOnServer(page, refresher);
    await expect(results.getByTestId("program-verdict")).toHaveText(/^Not solved: every test passes, but (a check fails|\d+ checks fail)$/);
    await expect(results.getByTestId("program-counts")).toHaveText(/^Tests (\d+) \/ \1 · Checks /);
    await expect(results.getByTestId("check-row").filter({ has: page.locator(".text-danger") }).first()).toBeVisible();
  });
});

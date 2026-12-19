// Post-deploy check of a live deployment at BASE_URL, in a real browser. CI runs it against
// production after every deploy and daily (.github/workflows/post-deploy.yml); run it yourself with
//   POSTDEPLOY=1 BASE_URL=https://ascend.engineering npx playwright test e2e/postdeploy.spec.ts --project=desktop
//
// Signed out it only reads: what /api/features says the deployment can do, the main pages and a lesson
// of every track at desktop and phone widths, and the Rust and Go exercises' sign-in prompt.
// Signed in it uses one long-lived account (SMOKE_EMAIL, SMOKE_PASSWORD; skipped without them):
// enrols it in the Rust and Go tracks if it is not already, runs a Rust and a Go exercise on the
// server, checks the endpoints that depend on other services (the audio bucket, the daily plan) and
// that an episode's file is served, then signs out. It leaves nothing that the next run would trip
// over: the account stays enrolled, and its latest attempts are the reference solutions.
//
// The expectations default to production's configuration; for a server without the builder or the
// audio bucket set EXPECT_COMPILED_EXERCISES=0 or EXPECT_AUDIO=0.
import { readFileSync } from "node:fs";
import { expect, test, type APIRequestContext, type Locator, type Page } from "@playwright/test";

test.skip(process.env.POSTDEPLOY !== "1", "set POSTDEPLOY=1 (and BASE_URL) to check a deployment");
// A trace records request bodies, the login's password included, and CI uploads the report of a
// failed run; screenshots of failures are kept.
test.use({ trace: "off" });

const expectCompiled = process.env.EXPECT_COMPILED_EXERCISES !== "0";
const expectAudio = process.env.EXPECT_AUDIO !== "0";

/** The widths a deploy is looked at in: a laptop and a phone. */
const WIDTHS = [
  { name: "desktop", use: { viewport: { width: 1360, height: 950 } } },
  { name: "phone", use: { viewport: { width: 390, height: 844 }, isMobile: true, hasTouch: true } },
];
const MAIN_PAGES = ["/", "/learn", "/learn/rust", "/learn/go", "/practice", "/practice/two-sum", "/roadmap", "/login"];

/** One exercise per compiled language: its lesson, its id, and the reference solution in this checkout. */
const EXERCISES = [
  { lesson: "rust/errors-and-types/errors-as-values", id: "convert-errors-on-purpose", ext: "rs" },
  { lesson: "go/concurrency/goroutine-lifetimes", id: "first-healthy-replica", ext: "go" },
];
/** A first build on a cold builder compiles the crates; later ones are quicker. */
const RUN_TIMEOUT = 120_000;

test.beforeEach(({}, info) => {
  // The tests set their own widths; another project would only repeat them.
  test.skip(info.project.name !== "desktop", "runs in the desktop project only");
});

/** Collects what a page does wrong while a test drives it: uncaught errors, console errors and 5xx answers. */
function watch(page: Page) {
  const problems: string[] = [];
  page.on("pageerror", (e) => problems.push(`${page.url()}: uncaught ${e.message.split("\n")[0]}`));
  page.on("console", (m) => {
    // A failed resource is logged as an error too; the 5xx are reported below with their path, and
    // signed out the session probe answers 401 by design.
    if (m.type() === "error" && !m.text().startsWith("Failed to load resource")) problems.push(`${page.url()}: console ${m.text().slice(0, 200)}`);
  });
  page.on("response", (r) => {
    if (r.status() >= 500) problems.push(`${r.status()} ${r.request().method()} ${new URL(r.url()).pathname}`);
  });
  return problems;
}

/** The first lesson of every track, from the deployment's own curriculum. */
async function aLessonPerTrack(request: APIRequestContext) {
  const res = await request.get("/api/curriculum");
  expect(res.status(), "GET /api/curriculum").toBe(200);
  const { tracks } = (await res.json()) as { tracks: { slug: string; modules: { slug: string }[] }[] };
  const lessons: string[] = [];
  for (const track of tracks) {
    const first = track.modules[0];
    if (!first) continue;
    const mod = await request.get(`/api/curriculum/modules/${first.slug}`);
    expect(mod.status(), `GET /api/curriculum/modules/${first.slug}`).toBe(200);
    const { lessons: list } = (await mod.json()) as { lessons: { slug: string }[] };
    if (list[0]) lessons.push(`/learn/${list[0].slug}`);
  }
  expect(lessons.length, "lessons sampled").toBeGreaterThan(1);
  return lessons;
}

test("/api/features reports what the deployment is configured for", async ({ request }) => {
  const res = await request.get("/api/features");
  expect(res.status()).toBe(200);
  const features = (await res.json()) as { compiled_exercises?: boolean; audio?: boolean };
  expect.soft(features.compiled_exercises, "compiled_exercises (Rust and Go: the builder)").toBe(expectCompiled);
  expect.soft(features.audio, "audio (the audio bucket's credentials)").toBe(expectAudio);
});

for (const { name, use } of WIDTHS) {
  test.describe(`signed out, ${name} (${use.viewport.width} px)`, () => {
    test.use(use);

    test("the main pages and a lesson of every track render cleanly", async ({ page, request }) => {
      test.setTimeout(6 * 60_000);
      const problems = watch(page);
      for (const url of [...MAIN_PAGES, ...(await aLessonPerTrack(request))]) {
        const res = await page.goto(url);
        expect.soft(res?.status(), `${url}: status`).toBe(200);
        await expect.soft(page.locator("h1").first(), `${url}: a heading`).toBeVisible();
        // Lazy blocks (diagrams, visualisations, exercises) mount after load; measure once they have.
        await page.waitForLoadState("networkidle").catch(() => {});
        const overflow = await page.evaluate(() => document.documentElement.scrollWidth - document.documentElement.clientWidth);
        expect.soft(overflow, `${url}: horizontal overflow (px)`).toBe(0);
      }
      expect(problems, "browser errors and 5xx answers").toEqual([]);
    });

    test("Rust and Go exercises ask for a sign-in", async ({ page }) => {
      test.skip(!expectCompiled, "EXPECT_COMPILED_EXERCISES=0");
      const problems = watch(page);
      for (const { lesson } of EXERCISES) {
        await page.goto(`/learn/${lesson}`);
        const exercise = page.getByTestId("exercise").first();
        await exercise.scrollIntoViewIfNeeded();
        await expect(exercise.getByTestId("sign-in-to-run"), lesson).toBeVisible();
        await expect(exercise.getByTestId("compiled-unavailable"), `${lesson}: "not available on this server"`).toHaveCount(0);
      }
      expect(problems, "browser errors and 5xx answers").toEqual([]);
    });
  });
}

test.describe("signed in, with the smoke account", () => {
  const email = process.env.SMOKE_EMAIL;
  const password = process.env.SMOKE_PASSWORD;
  test.use({ viewport: { width: 1360, height: 950 } });

  test("exercises run on the server, and the endpoints behind other services answer", async ({ page }) => {
    test.skip(!email || !password, "SMOKE_EMAIL and SMOKE_PASSWORD are not set: signed-in checks skipped");
    test.setTimeout(8 * 60_000);
    const problems = watch(page);

    // Signed in through the API, not the form, so the password is never part of a reported step.
    const login = await page.request.post("/api/auth/login", {
      data: { email, password },
      headers: { "X-Requested-With": "fetch" },
    });
    expect(login.status(), "the smoke account's login (check SMOKE_EMAIL and SMOKE_PASSWORD)").toBe(200);
    const user = (await login.json()) as { onboarded: boolean };
    try {
      if (!user.onboarded) await onboard(page);
      for (const track of ["rust", "go"]) await enrol(page, track);

      for (const { lesson, id, ext } of EXERCISES) {
        await test.step(`${lesson}#${id}`, () => starterFailsAndSolutionSolves(page, lesson, id, ext));
      }

      const paths = ["/api/daily", "/api/roadmap", "/api/progress", ...(expectAudio ? ["/api/audio", "/api/audio/review"] : [])];
      for (const path of paths) {
        const res = await page.request.get(path);
        expect.soft(res.status(), `GET ${path}`).toBe(200);
      }
      if (expectAudio) await anEpisodeIsServed(page);
      expect(problems, "browser errors and 5xx answers").toEqual([]);
    } finally {
      await page.request.post("/api/auth/logout", { headers: { "X-Requested-With": "fetch" } });
    }
  });
});

/** A freshly made account: the onboarding steps, with their defaults. */
async function onboard(page: Page) {
  await page.goto("/onboarding");
  await page.getByRole("button", { name: "Continue" }).click();
  await page.getByRole("button", { name: "Continue" }).click();
  await page.getByRole("button", { name: "Build my roadmap" }).click();
  await expect(page).toHaveURL(/\/roadmap/);
}

/** Enrols in an elective track from its page, unless already enrolled, and checks the roadmap agrees. */
async function enrol(page: Page, track: string) {
  await page.goto(`/learn/${track}`);
  const note = page.getByTestId("elective-note");
  const button = note.getByTestId("elective-enrol");
  await expect(button).toBeEnabled();
  if ((await button.textContent()) === "Enrol") await button.click();
  await expect(note.getByText("Enrolled", { exact: true })).toBeVisible();
  const roadmap = (await (await page.request.get("/api/roadmap")).json()) as { electives: { track_slug: string; enrolled: boolean }[] };
  expect(roadmap.electives.find((e) => e.track_slug === track)?.enrolled, `enrolled in ${track}`).toBe(true);
}

async function starterFailsAndSolutionSolves(page: Page, lesson: string, id: string, ext: string) {
  const { starter, index } = await starterOf(page, lesson, id);
  const solution = readFileSync(new URL(`../../solutions/exercises/${lesson}/${id}.${ext}`, import.meta.url), "utf8");
  // The learner's past attempts load with the page; the latest is put in the editor once they arrive.
  const attempts = page.waitForResponse((r) => {
    const path = decodeURIComponent(new URL(r.url()).pathname);
    return r.request().method() === "GET" && path.startsWith("/api/submissions/") && path.endsWith(`#${id}`);
  });
  await page.goto(`/learn/${lesson}`);
  const exercise = page.getByTestId("exercise").nth(index);
  await exercise.scrollIntoViewIfNeeded();
  const past = (await (await attempts).json()) as { code: string }[];
  // Wait for this run's own earlier attempt (the solution) to be restored before replacing it, or the
  // restore would land after the starter was typed and the "starter" run would grade the solution.
  if (past[0] && past[0].code.trim() !== starter.trim()) await expect(exercise.getByTestId("restored-attempt")).toBeVisible();

  await replaceCode(page, exercise, starter);
  const first = await run(page, exercise, starter);
  expect(first.passed, `${id}: the starter must not be solved (${first.said})`).toBe(false);
  await expect(first.results.getByTestId("program-verdict")).not.toHaveText("Solved");

  await replaceCode(page, exercise, solution);
  const second = await run(page, exercise, solution);
  expect(second.passed, `${id}: the reference solution must be solved (${second.said})`).toBe(true);
  await expect(second.results.getByTestId("program-verdict")).toHaveText("Solved");
}

/** The exercise's starter as the deployment serves it, and its position among the lesson's exercises. */
async function starterOf(page: Page, lesson: string, id: string) {
  const res = await page.request.get(`/api/lessons/${lesson}`);
  expect(res.status(), `GET /api/lessons/${lesson}`).toBe(200);
  const { exercises } = (await res.json()) as { exercises: { id: string; starter: Record<string, string> }[] };
  const index = exercises.findIndex((e) => e.id === id);
  expect(index, `${lesson} has the exercise ${id}`).toBeGreaterThanOrEqual(0);
  return { starter: Object.values(exercises[index]!.starter)[0] ?? "", index };
}

async function replaceCode(page: Page, exercise: Locator, code: string) {
  await exercise.locator("[role=tabpanel]").first().locator(".cm-content").click();
  await page.keyboard.press("ControlOrMeta+A");
  await page.keyboard.press("Delete");
  // One input event, so bracket auto-closing and auto-indent do not interfere.
  await page.keyboard.insertText(code);
}

/** Runs the exercise on the server; checks the editor sent `code`, and returns the verdict and its panel. */
async function run(page: Page, exercise: Locator, code: string) {
  const graded = page.waitForResponse((r) => r.request().method() === "POST" && new URL(r.url()).pathname === "/api/submissions", { timeout: RUN_TIMEOUT });
  await exercise.getByTestId("run-tests").click();
  const res = await graded;
  expect(res.status(), "POST /api/submissions").toBe(200);
  expect((res.request().postDataJSON() as { code: string }).code.trim(), "the code that was run").toBe(code.trim());
  const results = exercise.getByTestId("results");
  await expect(results).toBeVisible();
  // What the learner would read, for the failure message (a compile error, a build that timed out).
  const said = (await results.innerText()).split("\n").filter(Boolean).slice(0, 6).join(" / ").slice(0, 400);
  return { passed: ((await res.json()) as { passed: boolean }).passed, results, said };
}

/** The first episode's play link redirects to a signed URL, and the storage serves a range of the file. */
async function anEpisodeIsServed(page: Page) {
  const list = (await (await page.request.get("/api/audio")).json()) as { episodes: { name: string }[] };
  const first = list.episodes[0];
  expect(first, "the audio listing has an episode").toBeTruthy();
  const play = await page.request.get(`/api/audio/play/${encodeURIComponent(first!.name)}`, { maxRedirects: 0 });
  expect(play.status(), `GET /api/audio/play/${first!.name}`).toBe(307);
  // The signed URL is a credential for hours, and this check's log and report are public: fetched
  // outside Playwright's request context (whose steps and errors record the URL) and named by host only.
  const location = new URL(play.headers()["location"] ?? "", page.url());
  const what = `a ranged GET of the episode from ${location.host}`;
  const media = await fetch(location, { headers: { range: "bytes=0-1023" } }).catch((e: Error) => {
    throw new Error(`${what} failed: ${String(e.cause ?? e.message).replace(/\?\S*/g, "?…")}`);
  });
  expect(media.status, what).toBe(206);
}

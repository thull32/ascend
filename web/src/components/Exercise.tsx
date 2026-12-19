// Live-coding block used by lessons (exercise fences) and reused by the
// Problem page. Python and JavaScript run their tests in a worker for instant
// feedback, then the server re-runs them and records its verdict. Rust and Go
// run only on the server (compile, run each test, check warnings and rules).
// Persists a submission when signed in, and can hand the code to the coach.
import { CheckCircle2, ChevronDown, History, Lightbulb, Loader2, Lock, Play, Repeat, RotateCcw, ShieldAlert, XCircle } from "lucide-react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { useEffect, useId, useMemo, useRef, useState } from "react";
import { Link, useLocation } from "react-router";
import type { EditorView } from "@codemirror/view";
import { api, ApiError } from "../lib/api";
import { useAuth } from "../lib/auth";
import { isServerLanguage, LANG_LABEL, LINTERS, PROGRAM_FILES } from "../lib/languages";
import { useFeatures, useInvalidateProgress } from "../lib/queries";
import { formatDay } from "../lib/days";
import type { Diagnostic, ExerciseSpec, ForbidRule, GradedSubmission, PracticeSchedule, Submission, TestCase } from "../lib/types";
import { cn, plural, timeAgo } from "../lib/utils";
import { onRunnerStatus, runTests, warmRunner } from "../runner";
import type { RunResponse, TestResult } from "../runner/protocol";
import { CodeEditor, markerRange, type EditorLanguage, type EditorMarker } from "./CodeEditor";
import { Button, ErrorBox } from "./ui";
import { useCoachDock } from "./CoachDock";
import { Markdown, MarkdownText } from "./Markdown";
import { PastAttempts, pastAttemptsKey } from "./PastAttempts";
import { ProgramResults, runErrorMessage } from "./ProgramResults";

interface Props {
  source: string;
  lessonSlug?: string;
}

/** The element id of an exercise on its lesson page; the daily plan links to
 *  `/learn/<lesson>#exercise-<id>` (`exercise_anchor` in services/practice.rs). */
export const exerciseAnchor = (id: string) => `exercise-${id}`;

export default function ExerciseBlock({ source, lessonSlug }: Props) {
  const spec = useMemo<ExerciseSpec | null>(() => {
    try {
      return JSON.parse(source) as ExerciseSpec;
    } catch {
      return null;
    }
  }, [source]);
  const anchor = exerciseAnchor(spec?.id ?? "");
  // Opened at this exercise: scroll to it once it is on the page. The lesson
  // page's useScrollToHash looks for the target once, when the lesson has
  // loaded, and this block loads lazily, so on a first visit it is not there
  // yet. Both aim at the same element, a frame apart, so they never pull
  // different ways.
  useEffect(() => {
    if (!spec || window.location.hash !== `#${anchor}`) return;
    const frame = requestAnimationFrame(() => document.getElementById(anchor)?.scrollIntoView({ block: "start" }));
    return () => cancelAnimationFrame(frame);
  }, [anchor]); // eslint-disable-line react-hooks/exhaustive-deps
  if (!spec) return <ErrorBox error="Malformed exercise block" />;
  // The prompt is typeset as lesson prose at the small size; the title and
  // the runner opt out of the lesson's prose styles.
  return (
    <section className="my-8 scroll-mt-20" id={anchor} data-testid="exercise">
      <h3 className="not-prose mb-1 text-lg font-semibold">
        Exercise: <MarkdownText inline source={spec.title} />
      </h3>
      <Markdown source={spec.prompt} className="prose-ascend prose prose-sm mb-3 max-w-none text-muted" />
      <div className="not-prose">
        <CodeRunner
          targetKind="exercise"
          targetSlug={lessonSlug ? `${lessonSlug}#${spec.id}` : spec.id}
          entry={spec.entry}
          languages={spec.languages}
          starter={spec.starter}
          tests={spec.tests}
          hints={spec.hints}
          timeLimitMs={spec.time_limit_ms}
          testFile={spec.test_file}
          testNames={spec.test_names}
          lints={spec.lints}
          forbid={spec.forbid}
          coachContext={lessonSlug ? { kind: "lesson", slug: lessonSlug } : undefined}
        />
      </div>
    </section>
  );
}

export interface CodeRunnerProps {
  targetKind: "exercise" | "problem";
  targetSlug: string;
  entry: string | Record<string, string>;
  languages: string[];
  starter: Record<string, string>;
  tests: TestCase[];
  hints: string[];
  timeLimitMs: number;
  coachContext?: { kind: "lesson" | "problem"; slug: string };
  height?: string;
  onPassed?: () => void;
  /** Called on every code change; used by the interview room. */
  onCodeChange?: (code: string, language: EditorLanguage) => void;
  /** Disable the coach hand-off (solo interview mode). */
  noCoach?: boolean;
  /** Save attempts as submissions (off in interviews, where the code is kept with the interview). */
  persist?: boolean;
  /** Program exercises (rust/go): the read-only test file per language. */
  testFile?: Record<string, string>;
  /** Program exercises: the test names per language, for the count. */
  testNames?: Record<string, string[]>;
  /** Program exercises: lints beyond the defaults. */
  lints?: string[];
  /** Program exercises: what the learner's file must not do. */
  forbid?: ForbidRule[];
  /** Solving a solved problem again: start from the starter code, keep this
   *  attempt's draft apart (for this tab only), and leave the saved draft
   *  and earlier attempts as they are. */
  again?: boolean;
}

const NO_MARKERS: EditorMarker[] = [];

function storageKey(slug: string, lang: string) {
  return `ascend:code:${slug}:${lang}`;
}

/** Where the editor's draft is kept: the browser's storage, or, when
 *  solving again, this tab's storage under its own key. */
function readDraft(slug: string, lang: string, again: boolean): string | null {
  try {
    return again ? sessionStorage.getItem(`${storageKey(slug, lang)}:again`) : localStorage.getItem(storageKey(slug, lang));
  } catch {
    return null;
  }
}

function writeDraft(slug: string, lang: string, again: boolean, code: string) {
  try {
    if (again) sessionStorage.setItem(`${storageKey(slug, lang)}:again`, code);
    else localStorage.setItem(storageKey(slug, lang), code);
  } catch {
    /* ignore */
  }
}

function clearAgainDraft(slug: string, lang: string) {
  try {
    sessionStorage.removeItem(`${storageKey(slug, lang)}:again`);
  } catch {
    /* ignore */
  }
}

const declinedKey = (slug: string) => `ascend:code:${slug}:no-restore`;

function declined(slug: string) {
  try {
    return localStorage.getItem(declinedKey(slug)) === "1";
  } catch {
    return false;
  }
}

export function CodeRunner(props: CodeRunnerProps) {
  const { user } = useAuth();
  const invalidate = useInvalidateProgress();
  const qc = useQueryClient();
  const dock = useCoachDock();
  const location = useLocation();
  const langs = props.languages.filter((l) => l in props.starter) as EditorLanguage[];
  const preferred = (user?.preferred_language ?? "python") as EditorLanguage;
  const [language, setLanguage] = useState<EditorLanguage>(langs.includes(preferred) ? preferred : (langs[0] ?? "python"));
  const again = !!props.again;
  const [code, setCode] = useState<string>(() => load(props.targetSlug, language, props.starter, again));
  const [result, setResult] = useState<RunResponse | null>(null);
  const [running, setRunning] = useState(false);
  const [status, setStatus] = useState<string | null>(null);
  const [hintsShown, setHintsShown] = useState(0);
  const [showHidden, setShowHidden] = useState(false);
  const [saved, setSaved] = useState<Verdict | null>(null);
  /** The attempt put in the editor on arrival, when the browser had no draft. */
  const [restored, setRestored] = useState<Submission | null>(null);
  /** Rust/Go: the server's reply and the code it graded (markers show while the editor still holds that code). */
  const [graded, setGraded] = useState<{ result: GradedSubmission; code: string } | null>(null);
  /** Rust/Go: why the server did not grade the run. */
  const [runError, setRunError] = useState<string | null>(null);
  const [tab, setTab] = useState<"source" | "tests">("source");
  const [jump, setJump] = useState<{ d: Diagnostic; n: number } | null>(null);
  const views = useRef<{ source: EditorView | null; tests: EditorView | null }>({ source: null, tests: null });
  const tabIds = useId();
  const runId = useRef(0);
  const restoredFor = useRef<string | null>(null);
  const serverRun = isServerLanguage(language);
  const features = useFeatures();
  /** Rust/Go on a server with no compiler for them: say so before any code is written. */
  const noCompiler = serverRun && features.data?.compiled_exercises === false;
  const testFile = serverRun ? props.testFile?.[language] : undefined;
  const persist = !!user && props.persist !== false;
  const attempts = useQuery({
    queryKey: pastAttemptsKey(user?.id, props.targetSlug),
    queryFn: () => api.get<Submission[]>(`/submissions/${encodeURIComponent(props.targetSlug)}`),
    enabled: persist,
    staleTime: 30_000,
  });

  useEffect(() => {
    if (isServerLanguage(language)) {
      setStatus(null);
      return;
    }
    warmRunner(language);
    return onRunnerStatus(language, (m) => setStatus(m === "ready" ? null : m));
  }, [language]);

  useEffect(() => {
    setCode(load(props.targetSlug, language, props.starter, again));
    setResult(null);
    clearServerRun();
    setTab("source");
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [language, props.targetSlug, again]);

  // Clicking a diagnostic: show its file and put the cursor on its position.
  useEffect(() => {
    if (!jump) return;
    const view = views.current[jump.d.file === "tests" ? "tests" : "source"];
    if (!view) return;
    const { from } = markerRange(view.state.doc, jump.d);
    view.dispatch({ selection: { anchor: from }, scrollIntoView: true });
    view.focus();
  }, [jump]);

  const markersFor = (file: "source" | "tests") =>
    graded && (file === "tests" || graded.code === code) ? (graded.result.diagnostics ?? []).filter((d) => d.file === file && d.line > 0) : NO_MARKERS;
  // Markers clear as soon as the learner edits the code that was compiled.
  const sourceMarkers = useMemo(() => markersFor("source"), [graded, code]); // eslint-disable-line react-hooks/exhaustive-deps
  const testMarkers = useMemo(() => markersFor("tests"), [graded]); // eslint-disable-line react-hooks/exhaustive-deps

  const jumpTo = (d: Diagnostic) => {
    setTab(d.file === "tests" && testFile !== undefined ? "tests" : "source");
    setJump((j) => ({ d, n: (j?.n ?? 0) + 1 }));
  };

  function clearServerRun() {
    setGraded(null);
    setRunError(null);
  }

  useEffect(() => {
    writeDraft(props.targetSlug, language, again, code);
    props.onCodeChange?.(code, language);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [code, language]);

  const entry = typeof props.entry === "string" ? props.entry : (props.entry[language] ?? Object.values(props.entry)[0] ?? "solution");

  /** Rust/Go: there is no browser runner, so the server compiles, runs and records. */
  const runOnServer = async () => {
    const id = ++runId.current;
    setRestored(null);
    setRunning(true);
    clearServerRun();
    try {
      const result = await api.post<GradedSubmission>("/submissions", {
        target_kind: props.targetKind,
        target_slug: props.targetSlug,
        language,
        code,
      });
      if (id !== runId.current) return;
      setGraded({ result, code });
      invalidate();
      void qc.invalidateQueries({ queryKey: ["submissions"] });
      if (result.passed) props.onPassed?.();
    } catch (e) {
      if (id !== runId.current) return;
      setRunError(runErrorMessage(e));
    } finally {
      if (id === runId.current) setRunning(false);
    }
  };

  const run = async () => {
    if (isServerLanguage(language)) return runOnServer();
    const id = ++runId.current;
    setRestored(null);
    setRunning(true);
    setResult(null);
    setSaved(null);
    try {
      const res = await runTests(language, code, entry, props.tests, props.timeLimitMs);
      if (id !== runId.current) return;
      setResult(res);
      const passedCount = res.results.filter((r) => r.passed).length;
      if (user && !res.compileError && props.persist !== false) {
        // The server runs the code itself and records its own verdict; what
        // the browser computed is only for instant feedback.
        setSaved({ text: "Checking on the server…", tone: "muted" });
        try {
          const graded = await api.post<GradedSubmission>("/submissions", {
            target_kind: props.targetKind,
            target_slug: props.targetSlug,
            language,
            code,
            compiled: language === "typescript" ? res.compiled : undefined,
          });
          if (id !== runId.current) return;
          setSaved(serverVerdict(graded, passedCount === props.tests.length, again));
          // Solved again: the next time it is due here, start from scratch.
          if (again && graded.passed) clearAgainDraft(props.targetSlug, language);
          invalidate();
          void qc.invalidateQueries({ queryKey: ["submissions"] });
        } catch (e) {
          if (id !== runId.current) return;
          setSaved({
            text:
              e instanceof ApiError && e.status === 503
                ? "The server's check is busy, so this attempt was not recorded. Run again in a moment."
                : "Could not record this attempt.",
            tone: "warn",
          });
        }
      }
      if (passedCount === props.tests.length && res.results.length > 0) props.onPassed?.();
    } finally {
      if (id === runId.current) setRunning(false);
    }
  };

  const reset = () => {
    setCode(props.starter[language] ?? "");
    setResult(null);
    clearServerRun();
    if (restored) {
      // They chose a clean start: do not restore this target again here.
      try {
        localStorage.setItem(declinedKey(props.targetSlug), "1");
      } catch {
        /* ignore */
      }
    }
    setRestored(null);
  };

  /** Puts a past attempt in the editor, switching language if it needs to
   *  (the language effect then loads it from the draft just written). */
  const applyAttempt = (s: Submission) => {
    const lang = s.language as EditorLanguage;
    setResult(null);
    setSaved(null);
    clearServerRun();
    if (lang === language) {
      setCode(s.code);
      return;
    }
    writeDraft(props.targetSlug, lang, again, s.code);
    setLanguage(lang);
  };

  const loadAttempt = (s: Submission) => {
    const current = code.trim();
    if (current && current !== (props.starter[language] ?? "").trim() && current !== s.code.trim() && !confirm("Replace the code in the editor with this attempt?")) return;
    setRestored(null);
    applyAttempt(s);
  };

  // On arrival with nothing written here yet (a new device or browser), pick
  // up where the learner left off: their latest attempt, once per target.
  // Not when solving again: that starts from the starter code on purpose.
  useEffect(() => {
    if (again || !attempts.data || restoredFor.current === props.targetSlug) return;
    restoredFor.current = props.targetSlug;
    const last = attempts.data[0];
    const untouched = code.trim() === (props.starter[language] ?? "").trim() && !declined(props.targetSlug);
    if (!last || !untouched || !langs.includes(last.language as EditorLanguage) || last.code.trim() === code.trim()) return;
    applyAttempt(last);
    setRestored(last);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [attempts.data, props.targetSlug]);

  const passed = result ? result.results.filter((r) => r.passed).length : 0;
  const total = props.tests.length;
  const allPassed = !!result && !result.compileError && passed === total;
  const limit = `${Math.round(props.timeLimitMs / 1000)}s limit`;
  const serverTests = serverRun ? props.testNames?.[language]?.length : undefined;
  // The checks the server applies besides the tests: warnings always, the exercise's rules when it has any.
  const serverChecks = 1 + (props.forbid && props.forbid.length > 0 ? 1 : 0);
  const headerNote = serverRun
    ? `${serverTests != null ? `${plural(serverTests, "test")} · ` : ""}${plural(serverChecks, "check")} · ${limit} per test · runs on the server`
    : `${total} tests · ${limit}`;

  return (
    <div className="rounded-xl border border-line bg-elev">
      <div className="flex flex-wrap items-center gap-2 border-b border-line px-3 py-2">
        <div className="flex gap-1">
          {langs.map((l) => (
            <button
              key={l}
              onClick={() => setLanguage(l)}
              className={cn("rounded-md px-2.5 py-1 text-xs font-medium", l === language ? "bg-elev-2 text-fg" : "text-muted hover:text-fg")}
            >
              {LANG_LABEL[l] ?? l}
            </button>
          ))}
        </div>
        <span className="ml-auto text-xs text-muted">{status ?? headerNote}</span>
        <Button variant="ghost" onClick={reset} title="Reset to starter code" className="px-2">
          <RotateCcw className="h-4 w-4" />
        </Button>
        <Button
          onClick={run}
          disabled={running || (serverRun && !user) || noCompiler}
          title={noCompiler ? `${LANG_LABEL[language]} exercises are not available on this server` : serverRun && !user ? "Sign in to run the tests on the server" : undefined}
          data-testid="run-tests"
        >
          <Play className="h-4 w-4" /> {running ? "Running…" : "Run tests"}
        </Button>
      </div>
      {again && (
        <p className="flex items-center gap-2 border-b border-line bg-elev-2/50 px-3 py-1.5 text-xs text-muted" data-testid="again-note">
          <Repeat className="h-3.5 w-3.5 shrink-0" aria-hidden />
          Solving again from scratch. Your earlier attempts are under Past attempts.
        </p>
      )}
      {restored && !again && (
        <div className="flex flex-wrap items-center gap-2 border-b border-line bg-elev-2/50 px-3 py-1.5 text-xs text-muted" data-testid="restored-attempt">
          <History className="h-3.5 w-3.5" />
          <span>
            Picked up your last attempt from {timeAgo(restored.created_at)} ({restored.passed ? "passed" : "failed"} {restored.passed_count}/{restored.total_count}).
          </span>
          <button className="ml-auto text-accent hover:underline" onClick={reset}>
            Start from the starter code
          </button>
        </div>
      )}
      {serverRun && <ProgramRules language={language} lints={props.lints} forbid={props.forbid} />}
      {serverRun && testFile !== undefined ? (
        <div>
          <div role="tablist" aria-label="Files" className="flex gap-1 px-3 pt-2">
            {(["source", "tests"] as const).map((t) => (
              <button
                key={t}
                type="button"
                role="tab"
                id={`${tabIds}-${t}-tab`}
                aria-selected={tab === t}
                aria-controls={`${tabIds}-${t}`}
                data-testid={t === "tests" ? "test-file-tab" : "source-file-tab"}
                onClick={() => setTab(t)}
                className={cn(
                  "flex items-center gap-1.5 rounded-t-md border border-b-0 px-2.5 py-1 font-mono text-xs",
                  tab === t ? "border-line bg-elev-2 text-fg" : "border-transparent text-muted hover:text-fg",
                )}
              >
                {PROGRAM_FILES[language][t]}
                {t === "tests" && <Lock className="h-3 w-3" aria-label="read-only" />}
              </button>
            ))}
          </div>
          <div role="tabpanel" id={`${tabIds}-source`} aria-labelledby={`${tabIds}-source-tab`} hidden={tab !== "source"}>
            <CodeEditor
              value={code}
              onChange={setCode}
              language={language}
              height={props.height ?? "340px"}
              markers={sourceMarkers}
              onView={(v) => (views.current.source = v)}
              aria-label={`Your code, ${PROGRAM_FILES[language].source}`}
            />
          </div>
          <div role="tabpanel" id={`${tabIds}-tests`} aria-labelledby={`${tabIds}-tests-tab`} hidden={tab !== "tests"} data-testid="test-file">
            <CodeEditor
              value={testFile}
              language={language}
              readOnly
              height={props.height ?? "340px"}
              markers={testMarkers}
              onView={(v) => (views.current.tests = v)}
              aria-label={`The exercise's tests, ${PROGRAM_FILES[language].tests} (read-only)`}
            />
          </div>
        </div>
      ) : (
        <CodeEditor
          value={code}
          onChange={setCode}
          language={language}
          height={props.height ?? "340px"}
          markers={serverRun ? sourceMarkers : undefined}
          onView={(v) => (views.current.source = v)}
        />
      )}
      {serverRun && (
        <div aria-live="polite">
          {noCompiler ? (
            <p className="border-t border-line px-3 py-3 text-sm text-muted" data-testid="compiled-unavailable">
              {LANG_LABEL[language]} exercises cannot be run on this server: it has no compiler set up for them. You can still read the tests and write your solution here.
            </p>
          ) : !user ? (
            <p className="border-t border-line px-3 py-3 text-sm text-muted" data-testid="sign-in-to-run">
              {LANG_LABEL[language]} exercises are compiled and run on the server.{" "}
              <Link to="/login" state={{ from: location.pathname }} className="text-accent">
                Sign in
              </Link>{" "}
              to run the tests. You can read the tests and write your solution without an account.
            </p>
          ) : running ? (
            <p className="flex items-center gap-2 border-t border-line px-3 py-3 text-sm text-muted" data-testid="server-running">
              <Loader2 className="h-4 w-4 animate-spin" /> Compiling and running on the server…
            </p>
          ) : runError ? (
            <p className="border-t border-line px-3 py-3 text-sm text-warn" role="alert" data-testid="run-error">
              {runError}
            </p>
          ) : graded ? (
            <div className="border-t border-line px-3 py-3" data-testid="results">
              <ProgramResults graded={graded.result} language={language} onJump={jumpTo} />
            </div>
          ) : null}
        </div>
      )}
      {result && (
        <div className="border-t border-line px-3 py-3" data-testid="results">
          {result.compileError ? (
            <pre className="whitespace-pre-wrap rounded-lg border border-danger/40 bg-danger/10 p-3 text-xs text-danger">{result.compileError}</pre>
          ) : (
            <>
              <div className="mb-2 flex flex-wrap items-center gap-3 text-sm">
                <span className={cn("flex items-center gap-1.5 font-medium", allPassed ? "text-success" : "text-warn")}>
                  {allPassed ? <CheckCircle2 className="h-4 w-4" /> : <XCircle className="h-4 w-4" />}
                  {passed} / {total} passed
                </span>
                <span className="text-xs text-muted">{Math.round(result.totalMs)} ms</span>
                {saved && (
                  <span data-testid="server-verdict" className={cn("text-xs", saved.tone === "ok" ? "text-success" : saved.tone === "warn" ? "text-warn" : "text-muted")}>
                    {saved.text}
                  </span>
                )}
                {!user && <span className="text-xs text-muted">Sign in to save attempts.</span>}
              </div>
              <ul className="space-y-1.5">
                {result.results.map((r) => (
                  <TestRow key={r.index} r={r} reveal={showHidden} />
                ))}
              </ul>
              {result.results.some((r) => r.hidden && !r.passed) && !showHidden && (
                <button className="mt-2 text-xs text-accent" onClick={() => setShowHidden(true)}>
                  Reveal hidden test inputs
                </button>
              )}
            </>
          )}
        </div>
      )}
      {(props.hints.length > 0 || (props.coachContext && !props.noCoach)) && (
        <div className="flex flex-wrap items-center gap-2 border-t border-line px-3 py-2">
          {props.hints.length > 0 && hintsShown < props.hints.length && (
            <Button variant="ghost" onClick={() => setHintsShown((h) => h + 1)}>
              <Lightbulb className="h-4 w-4" /> Hint {hintsShown + 1} of {props.hints.length}
            </Button>
          )}
          {props.coachContext && !props.noCoach && user && (
            <Button
              variant="ghost"
              onClick={() => dock.open({ ...props.coachContext!, code, language }, "I'm stuck on this exercise. Can you ask me a question that helps me find the next step (no full solution)?")}
            >
              Ask the coach
            </Button>
          )}
        </div>
      )}
      {hintsShown > 0 && (
        <ol className="space-y-1 border-t border-line px-4 py-3 text-sm">
          {props.hints.slice(0, hintsShown).map((h, i) => (
            <li key={i} className="flex gap-2" data-testid="hint">
              <span className="text-muted">{i + 1}.</span>
              <MarkdownText inline links source={h} className="min-w-0 flex-1" />
            </li>
          ))}
        </ol>
      )}
      {persist && <PastAttempts targetSlug={props.targetSlug} languages={langs} onLoad={loadAttempt} />}
    </div>
  );
}

/** What passing takes beyond the tests, shown before the first run. */
function ProgramRules({ language, lints, forbid }: { language: "rust" | "go"; lints?: string[]; forbid?: ForbidRule[] }) {
  return (
    <div className="border-b border-line bg-elev-2/40 px-3 py-2 text-xs text-muted" data-testid="exercise-rules">
      <p className="flex items-start gap-1.5">
        <ShieldAlert className="mt-px h-3.5 w-3.5 shrink-0" />
        <span>
          To pass, every test must pass and {LINTERS[language]} must report no warnings in your file
          {lints && lints.length > 0 && (
            <>
              {" "}
              (including <span className="font-mono">{lints.join(", ")}</span>)
            </>
          )}
          .
        </span>
      </p>
      {forbid && forbid.length > 0 && (
        <div className="mt-1.5 pl-5" data-testid="forbid-rules">
          <span className="font-medium text-fg">Rules for this exercise:</span>
          <ul className="mt-0.5 list-disc space-y-0.5 pl-4 text-fg">
            {forbid.map((r) => (
              <li key={r.pattern}>
                <MarkdownText inline links source={r.message} />
              </li>
            ))}
          </ul>
        </div>
      )}
    </div>
  );
}

interface Verdict {
  text: string;
  tone: "ok" | "warn" | "muted";
}

/** What to say about the server's result, especially when it disagrees
 *  with the browser's (a time limit hit only there, say). */
function serverVerdict(graded: GradedSubmission, passedLocally: boolean, again = false): Verdict {
  const total = graded.total_count;
  const lastLine = (text: string) => text.trim().split("\n").pop() ?? text;
  if (graded.passed) return { text: solvedVerdict(total, graded.schedule, again), tone: "ok" };
  if (graded.compile_error) return { text: `Saved, but the server could not load this code: ${lastLine(graded.compile_error)}`, tone: "warn" };
  const failed = graded.tests.find((t) => !t.passed);
  const detail = failed ? ` Test ${failed.index + 1} failed there${failed.error ? `: ${lastLine(failed.error)}` : " with a different answer"}.` : "";
  return passedLocally
    ? { text: `Saved, but the server's check passed ${graded.passed_count} / ${total}.${detail}`, tone: "warn" }
    : { text: `Attempt saved (server check: ${graded.passed_count} / ${total} passed).`, tone: "muted" };
}

/** A pass, with when a problem comes back to be solved again: after a first
 *  solve, after a solve once it was due, and (when solving again) after one
 *  before it was due. */
function solvedVerdict(total: number, schedule: PracticeSchedule | undefined, again: boolean): string {
  const passed = `the server's check passed all ${total} tests`;
  const on = schedule ? formatDay(schedule.due) : "";
  switch (schedule?.change) {
    case "advanced":
      return `Solved again: ${passed}. It comes back on ${on}.`;
    case "scheduled":
      return `Solved: ${passed}. Saved to your progress. It comes back on ${on} to solve again.`;
    case "unchanged":
      if (again) return `Solved: ${passed}. It was not due yet, so it still comes back on ${on}.`;
  }
  return `Solved: ${passed}. Saved to your progress.`;
}

function load(slug: string, lang: string, starter: Record<string, string>, again: boolean): string {
  return readDraft(slug, lang, again) || (starter[lang] ?? "");
}

function TestRow({ r, reveal }: { r: TestResult; reveal: boolean }) {
  const [open, setOpen] = useState(false);
  const hiddenMasked = r.hidden && !reveal;
  return (
    <li className={cn("rounded-lg border px-2.5 py-1.5 text-xs", r.passed ? "border-success/30" : "border-danger/40 bg-danger/5")}>
      <button className="flex w-full items-center gap-2 text-left" onClick={() => setOpen((o) => !o)} disabled={hiddenMasked && r.passed}>
        {r.passed ? <CheckCircle2 className="h-3.5 w-3.5 text-success" /> : <XCircle className="h-3.5 w-3.5 text-danger" />}
        <span className="font-medium">
          Test {r.index + 1}
          {r.label ? ` · ${r.label}` : ""}
          {r.hidden ? " · hidden" : ""}
        </span>
        <span className="ml-auto text-muted">{r.ms.toFixed(1)} ms</span>
        {!(hiddenMasked && r.passed) && <ChevronDown className={cn("h-3.5 w-3.5 text-muted transition-transform", open && "rotate-180")} />}
      </button>
      {open && !(hiddenMasked && r.passed) && (
        <div className="mt-2 space-y-1 font-mono">
          {!hiddenMasked && (
            <>
              <div>
                <span className="text-muted">input: </span>
                {fmt(r.args)}
              </div>
              <div>
                <span className="text-muted">expected: </span>
                {fmt(r.expected)}
              </div>
            </>
          )}
          {r.error ? (
            <div className="whitespace-pre-wrap text-danger">{r.error}</div>
          ) : (
            <div>
              <span className="text-muted">got: </span>
              {fmt(r.actual)}
            </div>
          )}
          {r.stdout && <pre className="mt-1 max-h-32 overflow-auto rounded bg-code p-2 text-muted">{r.stdout}</pre>}
        </div>
      )}
    </li>
  );
}

function fmt(v: unknown): string {
  const s = JSON.stringify(v);
  return s.length > 400 ? `${s.slice(0, 400)}…` : s;
}

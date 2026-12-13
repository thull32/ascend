// Results of a Rust or Go run. The server compiled the learner's file with
// the exercise's test file, ran each test in its own instance, and applied the
// checks (warnings must be clean; the exercise's rules). The compiler's own
// rendering is the teaching material, so it is shown verbatim.
import { AlertTriangle, CheckCircle2, ChevronDown, XCircle } from "lucide-react";
import { useState } from "react";
import { ApiError } from "../lib/api";
import { PROGRAM_FILES, type ServerLanguage } from "../lib/languages";
import type { Diagnostic, GradedSubmission, GradedTest, SubmissionCheck } from "../lib/types";
import { cn, plural } from "../lib/utils";
import { MarkdownText } from "./Markdown";

const CHECK_LABEL: Record<string, string> = {
  lint: "Compiler and linter warnings",
  forbid: "Rules for this exercise",
};

interface Props {
  graded: GradedSubmission;
  language: ServerLanguage;
  /** Move the editor to a diagnostic's position (switching file tab if needed). */
  onJump: (d: Diagnostic) => void;
}

export function ProgramResults({ graded, language, onJump }: Props) {
  const diagnostics = [...(graded.diagnostics ?? [])].sort((a, b) => rank(a) - rank(b));
  const checks = graded.checks ?? [];
  const built = !graded.compile_error && !diagnostics.some((d) => d.severity === "error");
  const diagnosticsPanel = (diagnostics.length > 0 || graded.compile_error) && (
    <Diagnostics diagnostics={diagnostics} compileError={graded.compile_error} language={language} onJump={onJump} />
  );
  const testsPassed = graded.tests.filter((t) => t.passed).length;
  const checksPassed = checks.filter((c) => c.passed).length;
  return (
    <div data-testid="program-results">
      <div className="mb-2 flex flex-wrap items-center gap-x-3 gap-y-1 text-sm">
        <span data-testid="program-verdict" className={cn("flex items-center gap-1.5 font-medium", graded.passed ? "text-success" : built ? "text-warn" : "text-danger")}>
          {graded.passed ? <CheckCircle2 className="h-4 w-4 shrink-0" /> : <XCircle className="h-4 w-4 shrink-0" />}
          {headline(graded, built, testsPassed, checks.length - checksPassed)}
        </span>
        <span data-testid="program-counts" className="text-xs text-muted">
          {built ? (
            <>
              <Count label="Tests" passed={testsPassed} total={graded.tests.length} />
              {checks.length > 0 && (
                <>
                  {" · "}
                  <Count label="Checks" passed={checksPassed} total={checks.length} />
                </>
              )}
            </>
          ) : (
            "Tests not run"
          )}
        </span>
        {graded.runtime_ms != null && <span className="text-xs text-muted">{Math.round(graded.runtime_ms)} ms</span>}
        <span data-testid="server-verdict" className={cn("text-xs", graded.passed ? "text-success" : "text-muted")}>
          {graded.passed ? "Saved to your progress." : "Attempt saved."}
        </span>
      </div>
      {!built && diagnosticsPanel}
      <ul className="space-y-1.5">
        {built ? (
          graded.tests.map((t) => <ProgramTestRow key={t.index} t={t} />)
        ) : (
          <li className="rounded-lg border border-danger/40 bg-danger/5 px-2.5 py-1.5 text-xs" data-testid="tests-not-run">
            {graded.tests.length === 1 ? "The test" : `None of the ${graded.tests.length} tests`} ran: the code does not compile. Fix the errors above and run again.
          </li>
        )}
        {checks.map((c) => (
          <CheckRow key={c.id} c={c} />
        ))}
      </ul>
      {built && diagnosticsPanel && <div className="mt-3">{diagnosticsPanel}</div>}
    </div>
  );
}

/** The overall statement: solved, or the first reason it is not. */
function headline(graded: GradedSubmission, built: boolean, testsPassed: number, checksFailed: number): string {
  if (graded.passed) return "Solved";
  if (!built) return "Does not compile";
  const testsFailed = graded.tests.length - testsPassed;
  if (testsFailed > 0) return `Not solved: ${testsFailed === 1 ? "1 test fails" : `${testsFailed} tests fail`}`;
  if (checksFailed > 0) return `Not solved: every test passes, but ${checksFailed === 1 ? "a check fails" : `${checksFailed} checks fail`}`;
  return "Not solved";
}

function Count({ label, passed, total }: { label: string; passed: number; total: number }) {
  return (
    <span className={cn(passed === total ? "text-success" : "text-warn")}>
      {label} {passed} / {total}
    </span>
  );
}

const rank = (d: Diagnostic) => (d.severity === "error" ? 0 : 1);

function ProgramTestRow({ t }: { t: GradedTest }) {
  const [open, setOpen] = useState(false);
  const detail = !!(t.error || t.output);
  return (
    <li data-testid="test-row" className={cn("rounded-lg border px-2.5 py-1.5 text-xs", t.passed ? "border-success/30" : "border-danger/40 bg-danger/5")}>
      <button type="button" className="flex w-full items-center gap-2 text-left disabled:cursor-default" onClick={() => setOpen((o) => !o)} disabled={!detail} aria-expanded={detail ? open : undefined}>
        {t.passed ? <CheckCircle2 className="h-3.5 w-3.5 shrink-0 text-success" /> : <XCircle className="h-3.5 w-3.5 shrink-0 text-danger" />}
        <span className="min-w-0 break-all font-mono font-medium">{t.name ?? `Test ${t.index + 1}`}</span>
        {t.ms != null && <span className="ml-auto shrink-0 text-muted">{t.ms.toFixed(1)} ms</span>}
        {detail && <ChevronDown className={cn("h-3.5 w-3.5 shrink-0 text-muted transition-transform", t.ms == null && "ml-auto", open && "rotate-180")} />}
      </button>
      {open && detail && (
        <div className="mt-2 space-y-1">
          {t.error && <div className="whitespace-pre-wrap font-mono text-danger">{t.error}</div>}
          {t.output && <pre className="max-h-64 overflow-auto whitespace-pre-wrap rounded bg-code p-2 font-mono text-[11px] leading-relaxed">{t.output}</pre>}
        </div>
      )}
    </li>
  );
}

function CheckRow({ c }: { c: SubmissionCheck }) {
  return (
    <li data-testid="check-row" data-check={c.id} className={cn("rounded-lg border px-2.5 py-1.5 text-xs", c.passed ? "border-success/30" : "border-danger/40 bg-danger/5")}>
      <div className="flex items-center gap-2">
        {c.passed ? <CheckCircle2 className="h-3.5 w-3.5 shrink-0 text-success" /> : <XCircle className="h-3.5 w-3.5 shrink-0 text-danger" />}
        <span className="font-medium">{CHECK_LABEL[c.id] ?? c.id}</span>
      </div>
      {c.message && (
        <p className={cn("mt-1 whitespace-pre-wrap pl-5.5", c.passed ? "text-muted" : "text-fg")}>
          {/* A broken rule's message is the author's (`Line 4: no \`.clone()\``); the server's own are plain prose. */}
          {c.id === "forbid" ? <MarkdownText inline links source={c.message} /> : c.message}
        </p>
      )}
    </li>
  );
}

function Diagnostics({ diagnostics, compileError, language, onJump }: { diagnostics: Diagnostic[]; compileError: string | null; language: ServerLanguage; onJump: (d: Diagnostic) => void }) {
  const errors = diagnostics.filter((d) => d.severity === "error").length;
  const warnings = diagnostics.length - errors;
  const summary = [errors && plural(errors, "error"), warnings && plural(warnings, "warning")].filter(Boolean).join(", ");
  return (
    <section data-testid="diagnostics" aria-label="Compiler output" className="mb-3">
      <h4 className="mb-1.5 text-xs font-medium text-muted">Compiler output{summary ? `: ${summary}` : ""}</h4>
      {diagnostics.length === 0 && compileError ? (
        <pre data-testid="compile-error" className="overflow-x-auto rounded-lg border border-danger/40 bg-danger/5 p-2.5 font-mono text-[11px] leading-relaxed">
          {compileError}
        </pre>
      ) : (
        <ul className="space-y-1.5">
          {diagnostics.map((d, i) => (
            <DiagnosticItem key={i} d={d} language={language} onJump={onJump} />
          ))}
        </ul>
      )}
    </section>
  );
}

function DiagnosticItem({ d, language, onJump }: { d: Diagnostic; language: ServerLanguage; onJump: (d: Diagnostic) => void }) {
  const error = d.severity === "error";
  const positioned = d.line > 0;
  const file = PROGRAM_FILES[language][d.file === "tests" ? "tests" : "source"];
  const where = positioned ? `${file}:${d.line}${d.column > 0 ? `:${d.column}` : ""}` : file;
  return (
    <li data-testid="diagnostic" data-severity={d.severity} className={cn("overflow-hidden rounded-lg border text-xs", error ? "border-danger/50 bg-danger/5" : "border-warn/50 bg-warn/5")}>
      <button
        type="button"
        data-testid="diagnostic-goto"
        className="flex w-full items-start gap-2 px-2.5 py-1.5 text-left enabled:hover:bg-elev-2/60 disabled:cursor-default"
        onClick={() => onJump(d)}
        disabled={!positioned}
        title={positioned ? `Go to ${where}` : undefined}
      >
        {error ? <XCircle className="mt-0.5 h-3.5 w-3.5 shrink-0 text-danger" /> : <AlertTriangle className="mt-0.5 h-3.5 w-3.5 shrink-0 text-warn" />}
        <span className={cn("shrink-0 font-semibold", error ? "text-danger" : "text-warn")}>
          {error ? "Error" : "Warning"}
          {d.code ? ` ${d.code}` : ""}
        </span>
        <span className="min-w-0 flex-1">{d.message}</span>
        <span className={cn("shrink-0 font-mono text-muted", positioned && "underline decoration-dotted underline-offset-2")}>{where}</span>
      </button>
      {d.rendered && <pre className="overflow-x-auto border-t border-line/60 bg-code px-2.5 py-2 font-mono text-[11px] leading-relaxed">{d.rendered}</pre>}
    </li>
  );
}

/** What to tell the learner when the server did not grade the run. Nothing
 *  is recorded in any of these cases. */
export function runErrorMessage(e: unknown): string {
  const nothing = "Nothing was recorded.";
  if (!(e instanceof ApiError)) return `Could not reach the server. ${nothing}`;
  const said = e.message && !/^HTTP \d+$/.test(e.message) && e.message !== "internal error" ? sentence(e.message) : null;
  switch (e.status) {
    case 503:
      return said
        ? `${said} ${nothing}`
        : `The server could not compile this right now: its runners are busy, or Rust and Go are not set up on this server. ${nothing} Try again in a moment.`;
    case 429:
      return `You have run code a lot in a short time. ${e.retryAfter ? `Wait ${e.retryAfter} s` : "Wait a minute"} and run again. ${nothing}`;
    case 401:
      return `Your session has ended. Sign in again to run the tests. ${nothing}`;
    case 400:
    case 413:
    case 422:
      return `${said ?? "The server would not accept this code."} ${nothing}`;
    default:
      return `The server hit an error running this (HTTP ${e.status}). ${nothing} Try again in a moment.`;
  }
}

function sentence(s: string) {
  const t = s.trim();
  return /[.!?]$/.test(t) ? t : `${t}.`;
}

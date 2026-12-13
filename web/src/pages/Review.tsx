// Today's review: a few quiz questions from lessons already studied, on the
// same spaced schedule as the audio review. The list is read once when the
// page opens and stepped through here, since an answered question leaves
// the server's list.
import { useQueryClient } from "@tanstack/react-query";
import { ArrowRight, CheckCircle2, XCircle } from "lucide-react";
import { useEffect, useId, useState } from "react";
import { Link } from "react-router";
import { MarkdownText } from "../components/Markdown";
import { Button, Card, ErrorBox, PageTitle, Progress, Spinner } from "../components/ui";
import { api, ApiError } from "../lib/api";
import { describeDue } from "../lib/days";
import { useDaily, useDailyReview } from "../lib/queries";
import type { ReviewAnswer, ReviewSession } from "../lib/types";
import { useStudyBeat } from "../lib/useStudyBeat";
import { cn } from "../lib/utils";

export default function Review() {
  useStudyBeat();
  const query = useDailyReview();
  const daily = useDaily();
  const qc = useQueryClient();
  const [session, setSession] = useState<ReviewSession | null>(null);
  const [index, setIndex] = useState(0);
  const [chosen, setChosen] = useState<number | null>(null);
  const [result, setResult] = useState<ReviewAnswer | null>(null);
  const [answered, setAnswered] = useState(0);
  const [right, setRight] = useState(0);
  const [skipped, setSkipped] = useState(false);
  // The server's cap was reached (answers from another tab count too).
  const [capped, setCapped] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<unknown>(null);
  const questionId = useId();

  useEffect(() => {
    if (query.data && !session) setSession(query.data);
  }, [query.data, session]);

  if (query.error && !session) return <ErrorBox error={query.error} className="mx-auto mt-10 max-w-2xl" />;
  if (!session) return <Spinner className="mt-20" />;

  const questions = session.questions;
  const total = questions.length;
  const question = questions[index];

  const submit = async () => {
    if (!question || chosen === null) return;
    setBusy(true);
    setError(null);
    try {
      const r = await api.post<ReviewAnswer>("/daily/review/answer", { question: question.id, chosen });
      setResult(r);
      setAnswered((n) => n + 1);
      if (r.correct) setRight((n) => n + 1);
      void qc.invalidateQueries({ queryKey: ["daily"] });
      void qc.invalidateQueries({ queryKey: ["progress"] });
    } catch (e) {
      // Refusals, by the server's messages (crates/core/src/services/daily.rs).
      if (e instanceof ApiError && e.status === 422 && e.message.includes("review is finished")) {
        setCapped(true);
        void qc.invalidateQueries({ queryKey: ["daily"] });
        return;
      }
      // Answered already, or today's new questions were used up, for example
      // in another tab: move past it.
      if (e instanceof ApiError && e.status === 422) setSkipped(true);
      setError(e);
    } finally {
      setBusy(false);
    }
  };

  const next = () => {
    setIndex((i) => i + 1);
    setChosen(null);
    setResult(null);
    setSkipped(false);
    setError(null);
  };

  if (!question || capped) {
    const today = session.done + answered;
    return (
      <div className="mx-auto max-w-2xl">
        <PageTitle title="Review" />
        <Card>
          {capped ? (
            <>
              <h2 className="flex items-center gap-2 font-medium">
                <CheckCircle2 className="h-5 w-5 text-success" aria-hidden /> Today's review is done
              </h2>
              <p className="mt-1 text-sm text-muted">
                You have answered today's {session.target} questions, counting any answered in another tab or device. More come due tomorrow.
              </p>
            </>
          ) : today === 0 ? (
            <>
              <h2 className="font-medium">Nothing to review yet</h2>
              <p className="mt-1 text-sm text-muted">
                Questions come from the lessons you study. Reading a lesson that has a quiz, or taking its quiz, adds its questions here, and they come
                back on a schedule so you keep what you learned.
              </p>
            </>
          ) : (
            <>
              <h2 className="flex items-center gap-2 font-medium">
                <CheckCircle2 className="h-5 w-5 text-success" aria-hidden /> Today's review is done
              </h2>
              <p className="mt-1 text-sm text-muted">
                You answered {today === 1 ? "1 question" : `${today} questions`} today
                {answered > 0 ? `, ${right} of ${answered} right on this visit` : ""}. More come due tomorrow.
              </p>
            </>
          )}
          <Link to="/dashboard" className="mt-4 inline-flex items-center gap-1 text-sm text-accent hover:underline">
            Back to the dashboard <ArrowRight className="h-4 w-4" />
          </Link>
        </Card>
      </div>
    );
  }

  return (
    <div className="mx-auto max-w-2xl">
      <PageTitle title="Review" subtitle="A few questions from lessons you have studied, spaced out so they stick." />
      <Card>
        <div className="mb-4">
          <div className="mb-1 flex items-baseline justify-between text-xs text-muted">
            <span>
              {index + 1} of {total}
            </span>
            <span>{question.new ? "New question" : "Coming back"}</span>
          </div>
          <Progress value={index + (result || skipped ? 1 : 0)} max={total} />
        </div>
        <p className="text-xs text-muted">{question.lesson_title}</p>
        {/* Question text may hold code blocks, which a <legend> cannot, so it labels the group instead. */}
        <div id={questionId} className="mb-3 mt-1 font-medium" data-testid="review-question">
          <MarkdownText source={question.q} />
        </div>
        <fieldset aria-labelledby={questionId}>
          <div className="space-y-1.5">
            {question.options.map((opt, oi) => {
              const picked = chosen === oi;
              let tone = "";
              let note: string | null = null;
              if (result) {
                if (oi === result.answer) {
                  tone = "border-success bg-success/10";
                  note = "Correct answer";
                } else if (picked) {
                  tone = "border-danger bg-danger/10";
                  note = "Your answer";
                }
              } else if (picked) tone = "border-accent bg-accent/10";
              return (
                <label key={oi} className={cn("flex cursor-pointer items-start gap-2 rounded-lg border border-line px-3 py-2 text-sm hover:bg-elev-2", tone)}>
                  <input
                    type="radio"
                    name={`review-${question.id}`}
                    className="mt-1"
                    checked={picked}
                    disabled={!!result || busy || skipped}
                    onChange={() => setChosen(oi)}
                  />
                  <MarkdownText inline source={opt} className="min-w-0 flex-1" />
                  {note && <span className="shrink-0 text-xs font-medium text-muted">{note}</span>}
                </label>
              );
            })}
          </div>
        </fieldset>

        {result && (
          <div className="mt-4" aria-live="polite">
            <p className={cn("flex items-center gap-2 text-sm font-medium", result.correct ? "text-success" : "text-danger")}>
              {result.correct ? <CheckCircle2 className="h-4 w-4" aria-hidden /> : <XCircle className="h-4 w-4" aria-hidden />}
              {result.correct ? "Right" : "Not quite"}
            </p>
            <MarkdownText source={result.explanation} className="mt-1 text-sm" />
            <p className="mt-2 text-xs text-muted">
              This question comes back {describeDue(daily.data?.day, result.due)}.{" "}
              <Link to={`/learn/${question.lesson}`} className="text-accent hover:underline">
                Open the lesson
              </Link>
            </p>
          </div>
        )}
        {error ? (
          <ErrorBox error={skipped ? new Error(skipReason(error)) : error} className="mt-4" />
        ) : null}

        <div className="mt-5 flex items-center gap-3">
          {result || skipped ? (
            <Button onClick={next} autoFocus>
              {index + 1 < total ? "Next" : "Finish"} <ArrowRight className="h-4 w-4" />
            </Button>
          ) : (
            <Button onClick={submit} disabled={chosen === null || busy}>
              {busy ? "Checking…" : "Check"}
            </Button>
          )}
        </div>
      </Card>
    </div>
  );
}

function skipReason(error: unknown): string {
  if (error instanceof ApiError && error.message.includes("new review questions")) {
    return "You have had today's new questions, so this one waits for another day. Move on to the next one.";
  }
  return "This question has already been answered today. Move on to the next one.";
}

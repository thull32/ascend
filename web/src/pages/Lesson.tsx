import { ArrowLeft, ArrowRight, Check, CheckCircle2, Headphones, List, MessageSquare } from "lucide-react";
import { useEffect, useState } from "react";
import { Link, useLocation, useParams } from "react-router";
import { useAuth } from "../lib/auth";
import { useLesson, useProgress, useSetLessonStatus } from "../lib/queries";
import { sectionIds } from "../lib/reading";
import { useReadingPosition, useScrollToHash } from "../lib/useReadingPosition";
import { useStudyBeat } from "../lib/useStudyBeat";
import { formatDuration, useAudio } from "../lib/audio";
import { Badge, Button, Crumbs, Spinner } from "../components/ui";
import { Markdown } from "../components/Markdown";
import { Comments } from "../components/Comments";
import { ReportProblem } from "../components/ReportProblem";
import { useCoachDock } from "../components/CoachDock";
import { cn, difficultyColor } from "../lib/utils";
import NotFound from "./NotFound";

export default function LessonPage() {
  const { track = "", module = "", lesson = "" } = useParams();
  const slug = `${track}/${module}/${lesson}`;
  const q = useLesson(slug);
  const { user } = useAuth();
  const progress = useProgress();
  const setStatus = useSetLessonStatus();
  const dock = useCoachDock();
  const audio = useAudio();
  const [tocOpen, setTocOpen] = useState(false);
  useStudyBeat();
  const { hash } = useLocation();
  const sections = sectionIds(q.data?.toc ?? []);
  const saved = progress.data?.positions[slug] ?? null;
  const reached = useReadingPosition(slug, sections, saved, !!user && !!progress.data && !!q.data);
  // Where the reader stopped, as it was when the page opened: it does not
  // follow them as they read on.
  const [resume, setResume] = useState<{ slug: string; id: string | null } | null>(null);
  useEffect(() => {
    if (progress.data && resume?.slug !== slug) setResume({ slug, id: progress.data.positions[slug] ?? null });
  }, [progress.data, slug, resume?.slug]);
  useScrollToHash(hash, !!q.data, slug);

  // Mark "in progress" on first open; scroll to top on navigation, unless
  // the link names a heading (useScrollToHash).
  useEffect(() => {
    if (!window.location.hash) window.scrollTo({ top: 0 });
    setTocOpen(false);
  }, [slug]);
  useEffect(() => {
    if (user && q.data && progress.data && !progress.data.completed_slugs.includes(slug) && !progress.data.in_progress_slugs.includes(slug)) {
      setStatus.mutate({ slug, status: "in_progress" });
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [user?.id, q.data?.summary.slug, progress.data?.completed_slugs.length]);

  if (q.isLoading) return <Spinner className="mt-20" />;
  if (!q.data) return <NotFound />;
  const l = q.data;
  const completed = progress.data?.completed_slugs.includes(slug) ?? false;
  const reachedIds = new Set(sections.slice(0, reached + 1));
  const stoppedAt = resume?.slug === slug && resume.id ? l.toc.find((h) => h.level === 2 && h.id === resume.id) : undefined;

  return (
    <div className="mx-auto flex max-w-6xl gap-8">
      <article className="min-w-0 flex-1">
        <Crumbs items={[{ to: "/learn", label: "Curriculum" }, { to: `/learn/${l.track_slug}`, label: l.track_title }, { to: `/learn/${l.module_slug}`, label: l.module_title }, { label: l.summary.title }]} />
        <header className="mb-6">
          <h1 className="break-words text-3xl font-semibold tracking-tight">{l.summary.title}</h1>
          <p className="mt-2 text-muted">{l.summary.description}</p>
          <div className="mt-3 flex flex-wrap items-center gap-2">
            <Badge className={cn(difficultyColor(l.summary.difficulty))}>{l.summary.difficulty}</Badge>
            <Badge>{l.summary.minutes} min</Badge>
            {(() => {
              const e = audio.data?.episodes.find((x) => x.lesson === lesson);
              return e ? (
                <Link to={`/listen?play=${encodeURIComponent(e.name)}`} className="flex items-center gap-1 rounded-full border border-accent px-2 py-0.5 text-xs text-accent hover:bg-elev-2">
                  <Headphones className="h-3 w-3" /> Listen, {formatDuration(e.duration)}
                </Link>
              ) : null;
            })()}
            {l.summary.tags.filter((t) => !t.startsWith("pattern:")).slice(0, 5).map((t) => (
              <Badge key={t}>{t}</Badge>
            ))}
            <button className="ml-auto flex items-center gap-1 text-xs text-muted lg:hidden" onClick={() => setTocOpen((v) => !v)}>
              <List className="h-4 w-4" /> Contents
            </button>
          </div>
          {tocOpen && <Toc toc={l.toc} reached={reachedIds} className="mt-3 lg:hidden" />}
          {stoppedAt && !completed ? (
            <p className="mt-3 text-sm text-muted" data-testid="resume">
              You stopped at{" "}
              <a href={`#${stoppedAt.id}`} className="text-accent underline">
                {stoppedAt.text}
              </a>
              .
            </p>
          ) : null}
        </header>

        <Markdown source={l.body} lessonSlug={slug} className="prose-ascend prose max-w-none" />

        {l.problems.length > 0 && (
          <section className="mt-10 rounded-xl border border-line bg-elev p-4">
            <h2 className="font-semibold">Practice this</h2>
            <ul className="mt-2 grid gap-2 sm:grid-cols-2">
              {l.problems.map((p) => (
                <li key={p.slug}>
                  <Link to={`/practice/${p.slug}`} className="flex items-center justify-between rounded-lg border border-line px-3 py-2 text-sm hover:bg-elev-2">
                    <span>{p.title}</span>
                    <span className={cn("text-xs", difficultyColor(p.difficulty))}>{p.difficulty}</span>
                  </Link>
                </li>
              ))}
            </ul>
          </section>
        )}

        <footer className="mt-10 flex flex-wrap items-center gap-3 border-t border-line pt-6">
          {user ? (
            <Button variant={completed ? "secondary" : "primary"} onClick={() => setStatus.mutate({ slug, status: completed ? "in_progress" : "completed" })} data-testid="mark-complete">
              <CheckCircle2 className="h-4 w-4" /> {completed ? "Read" : "Mark as read"}
            </Button>
          ) : (
            <Link to="/login" className="text-sm text-accent">
              Sign in to track progress
            </Link>
          )}
          {user && (
            <Button variant="ghost" onClick={() => dock.open({ kind: "lesson", slug })}>
              <MessageSquare className="h-4 w-4" /> Ask the coach
            </Button>
          )}
          <div className="ml-auto flex gap-2">
            {l.prev && (
              <Link to={`/learn/${l.prev.slug}`} className="inline-flex items-center gap-1 rounded-lg border border-line px-3 py-2 text-sm hover:bg-elev-2">
                <ArrowLeft className="h-4 w-4" /> <span className="hidden sm:inline">{l.prev.title}</span>
                <span className="sm:hidden">Prev</span>
              </Link>
            )}
            {l.next && (
              <Link to={`/learn/${l.next.slug}`} className="inline-flex items-center gap-1 rounded-lg bg-accent-strong px-3 py-2 text-sm text-white hover:bg-accent" data-testid="next-lesson">
                <span className="hidden sm:inline">{l.next.title}</span>
                <span className="sm:hidden">Next</span> <ArrowRight className="h-4 w-4" />
              </Link>
            )}
          </div>
        </footer>

        {user && <p className="mt-3 text-xs text-muted">This tracks your reading. Quiz results and solved exercises are recorded separately.</p>}

        <ReportProblem kind="lesson" slug={slug} />
        <Comments kind="lesson" slug={slug} />
      </article>

      <aside className="sticky top-20 hidden h-[calc(100vh-6rem)] w-64 shrink-0 overflow-y-auto lg:block">
        <p className="mb-2 text-xs font-semibold uppercase tracking-wide text-muted">In this lesson</p>
        <Toc toc={l.toc} reached={reachedIds} />
        <p className="mb-2 mt-6 text-xs font-semibold uppercase tracking-wide text-muted">{l.module_title}</p>
        <ol className="space-y-1">
          {l.siblings.map((s, i) => (
            <li key={s.slug}>
              <Link to={`/learn/${s.slug}`} className={cn("block truncate rounded px-2 py-1 text-sm", s.slug === slug ? "bg-elev-2 text-fg" : "text-muted hover:text-fg")}>
                {progress.data?.completed_slugs.includes(s.slug) ? "✓ " : `${i + 1}. `}
                {s.title}
              </Link>
            </li>
          ))}
        </ol>
      </aside>
    </div>
  );
}

/** The lesson's headings; sections already reached carry a tick (and say
 *  so to screen readers). */
function Toc({ toc, reached, className }: { toc: { level: number; text: string; id: string }[]; reached: Set<string>; className?: string }) {
  return (
    <ul className={cn("space-y-1 text-sm", className)}>
      {toc.map((h) => {
        const done = h.level === 2 && reached.has(h.id);
        return (
          <li key={h.id} className={h.level === 3 ? "pl-3" : ""}>
            <a href={`#${h.id}`} className="flex items-center gap-1 text-muted hover:text-fg">
              {done ? <Check className="h-3.5 w-3.5 shrink-0 text-success" aria-hidden /> : null}
              <span className="truncate">{h.text}</span>
              {done ? <span className="sr-only">, reached</span> : null}
            </a>
          </li>
        );
      })}
    </ul>
  );
}

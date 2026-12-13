import { Check, Lock, Star, StarOff } from "lucide-react";
import { Link } from "react-router";
import { useAuth } from "../lib/auth";
import { useRoadmap, useSetElective, useSetModulePreference } from "../lib/queries";
import { Badge, Button, ErrorBox, PageTitle, Progress, Spinner } from "../components/ui";
import { cn, formatHours } from "../lib/utils";
import type { RoadmapElective, RoadmapModule } from "../lib/types";
import { RoadmapPersonaliser } from "../components/RoadmapPersonaliser";
import { TrackIcon } from "../components/TrackIcon";

export default function RoadmapPage() {
  const { user } = useAuth();
  const roadmap = useRoadmap();
  const setPref = useSetModulePreference();
  const setElective = useSetElective();
  if (!roadmap.data) return <Spinner className="mt-20" />;
  const r = roadmap.data;
  return (
    <div className="mx-auto max-w-4xl">
      <PageTitle
        title="Your roadmap"
        subtitle={
          user
            ? `${formatHours(r.remaining_hours)} remaining at ${user.weekly_hours} h/week ≈ ${Math.ceil(r.weeks_at_current_pace)} weeks. Mark modules you already know as confident; star the ones you need first.`
            : "The full path, foundations to senior craft. Sign in to personalise it and track progress."
        }
      />
      {user && <RoadmapPersonaliser moduleTitles={Object.fromEntries(r.phases.flatMap((p) => p.modules.map((m) => [m.slug, `${m.track_title} / ${m.title}`])))} />}
      <ol className="space-y-8">
        {r.phases.map((phase) => (
          <li key={phase.phase}>
            <h2 className="mb-3 flex items-center gap-3 text-lg font-semibold">
              <span className="flex h-7 w-7 items-center justify-center rounded-full bg-accent/20 text-sm text-accent">{phase.phase}</span>
              {phase.title}
            </h2>
            <ol className="space-y-2 border-l border-line pl-5">
              {phase.modules.map((m) => (
                <ModuleRow key={m.slug} m={m} canEdit={!!user} onPref={(preference) => setPref.mutate({ slug: m.slug, preference })} />
              ))}
            </ol>
          </li>
        ))}
      </ol>
      {r.electives.length > 0 && (
        <section className="mt-10" data-testid="roadmap-electives">
          <h2 className="text-lg font-semibold">Electives</h2>
          <p className="mb-3 mt-1 text-sm text-muted">
            Language tracks and other electives sit outside the roadmap and never count toward the hours above.{" "}
            {user ? (
              "Enrol in one to follow it alongside; leave whenever you like, and your progress stays."
            ) : (
              <>
                <Link to="/login" className="text-accent">
                  Sign in
                </Link>{" "}
                to enrol in one and follow it alongside.
              </>
            )}
          </p>
          {setElective.error && <ErrorBox error={setElective.error} className="mb-3" />}
          <ul className="space-y-2">
            {r.electives.map((e) => (
              <ElectiveRow
                key={e.track_slug}
                e={e}
                canEnrol={!!user}
                busy={setElective.isPending && setElective.variables?.track === e.track_slug}
                onEnrol={(enrolled) => setElective.mutate({ track: e.track_slug, enrolled })}
              />
            ))}
          </ul>
        </section>
      )}
    </div>
  );
}

export function ElectiveRow({ e, canEnrol, busy, onEnrol }: { e: RoadmapElective; canEnrol: boolean; busy: boolean; onEnrol: (enrolled: boolean) => void }) {
  const done = e.lesson_count > 0 && e.completed === e.lesson_count;
  return (
    <li className={cn("rounded-xl border border-line bg-elev p-4", e.enrolled && "border-accent/60")} data-testid="roadmap-elective">
      <div className="flex flex-wrap items-start justify-between gap-2">
        <div className="min-w-0">
          <div className="flex items-center gap-2">
            <TrackIcon name={e.icon} className="h-4 w-4 shrink-0 text-accent" />
            <Link to={`/learn/${e.track_slug}`} className="font-medium hover:text-accent">
              {e.track_title}
            </Link>
            {e.enrolled && <Badge className="text-accent">Enrolled</Badge>}
          </div>
          <p className="text-xs text-muted">
            {e.modules.length} modules · {e.lesson_count} lessons · {formatHours(e.estimated_hours)}
          </p>
          <p className="mt-1 text-sm text-muted">{e.description}</p>
        </div>
        {canEnrol && (
          <Button variant={e.enrolled ? "ghost" : "secondary"} className="shrink-0 px-2.5 py-1 text-xs" disabled={busy} onClick={() => onEnrol(!e.enrolled)}>
            {e.enrolled ? "Leave" : "Enrol"}
          </Button>
        )}
      </div>
      {(e.enrolled || e.completed > 0) && <Progress value={e.completed} max={e.lesson_count} className="mt-3" />}
      {e.next_lesson && (
        <Link to={`/learn/${e.next_lesson.slug}`} className="mt-2 inline-block text-xs text-accent">
          {e.completed > 0 ? "Continue" : "Start"}: {e.next_lesson.title} →
        </Link>
      )}
      {e.enrolled && done && <p className="mt-2 text-xs text-success">Complete</p>}
    </li>
  );
}

function ModuleRow({ m, canEdit, onPref }: { m: RoadmapModule; canEdit: boolean; onPref: (p: "normal" | "confident" | "priority") => void }) {
  const done = m.completed === m.lesson_count;
  const skipped = m.preference === "confident";
  return (
    <li className={cn("relative rounded-xl border border-line bg-elev p-4", skipped && "opacity-60", m.preference === "priority" && "border-accent/60")} data-testid="roadmap-module">
      <span className={cn("absolute -left-[27px] top-5 h-3 w-3 rounded-full border-2 border-bg", done ? "bg-success" : m.completed > 0 ? "bg-accent" : "bg-line")} />
      <div className="flex flex-wrap items-start justify-between gap-2">
        <div className="min-w-0">
          <Link to={`/learn/${m.slug}`} className="font-medium hover:text-accent">
            {m.title}
          </Link>
          <p className="text-xs text-muted">
            {m.track_title} · {m.lesson_count} lessons · {formatHours(m.estimated_hours)}
          </p>
          <p className="mt-1 text-sm text-muted">{m.description}</p>
          {m.locked_by.length > 0 && !skipped && (
            <p className="mt-1 flex items-center gap-1 text-xs text-warn">
              <Lock className="h-3 w-3" /> Suggested first: {m.locked_by.join(", ")}
            </p>
          )}
        </div>
        {canEdit && (
          <div className="flex shrink-0 gap-1">
            <button
              onClick={() => onPref(m.preference === "priority" ? "normal" : "priority")}
              className={cn("rounded-md p-1.5 hover:bg-elev-2", m.preference === "priority" ? "text-accent" : "text-muted")}
              title={m.preference === "priority" ? "Remove priority" : "Prioritise"}
              aria-label="Toggle priority"
            >
              {m.preference === "priority" ? <Star className="h-4 w-4 fill-current" /> : <StarOff className="h-4 w-4" />}
            </button>
            <button
              onClick={() => onPref(skipped ? "normal" : "confident")}
              className={cn("rounded-md px-2 py-1 text-xs hover:bg-elev-2", skipped ? "text-success" : "text-muted")}
              title="I already know this"
            >
              <Check className="mr-1 inline h-3.5 w-3.5" />
              {skipped ? "Confident" : "I know this"}
            </button>
          </div>
        )}
      </div>
      {!skipped && <Progress value={m.completed} max={m.lesson_count} className="mt-3" />}
      {!skipped && !done && m.first_incomplete_lesson && (
        <Link to={`/learn/${m.first_incomplete_lesson}`} className="mt-2 inline-block text-xs text-accent">
          {m.completed > 0 ? "Continue" : "Start"} →
        </Link>
      )}
    </li>
  );
}

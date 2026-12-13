import { Link } from "react-router";
import { useCurriculum, useProgress } from "../lib/queries";
import { PageTitle, Progress, Spinner } from "../components/ui";
import { plural, trackSummary } from "../lib/utils";
import { TrackIcon } from "../components/TrackIcon";
import type { ProgressSummary, TrackOverview } from "../lib/types";

/** Core tracks grouped by phase, in curriculum order, and the electives apart. */
export function groupTracks(tracks: TrackOverview[]) {
  const phases = new Map<number, TrackOverview[]>();
  const electives: TrackOverview[] = [];
  for (const t of tracks) {
    if (t.elective || t.phase === null) electives.push(t);
    else phases.set(t.phase, [...(phases.get(t.phase) ?? []), t]);
  }
  return { phases, electives };
}

export default function Learn() {
  const curriculum = useCurriculum();
  const progress = useProgress();
  if (!curriculum.data) return <Spinner className="mt-20" />;
  const { phases, electives } = groupTracks(curriculum.data.tracks);
  const core = [...phases.values()].flat();
  const coreLessons = core.reduce((n, t) => n + t.lesson_count, 0);
  return (
    <div>
      <PageTitle title="Curriculum" subtitle={`${plural(coreLessons, "lesson")} across ${plural(core.length, "track")}.Everything a senior engineer at a top-tier company is expected to know, in the order it should be learned.`} />
      {[...phases.entries()].map(([phase, tracks]) => (
        <section key={phase} className="mb-8">
          <h2 className="mb-3 text-xs font-semibold uppercase tracking-wide text-muted">Phase {phase}</h2>
          <TrackGrid tracks={tracks} progress={progress.data} />
        </section>
      ))}
      {electives.length > 0 && (
        <section className="mb-8" data-testid="elective-tracks">
          <h2 className="text-xs font-semibold uppercase tracking-wide text-muted">Languages and electives</h2>
          <p className="mb-3 mt-1 text-sm text-muted">
            Outside the core path. Enrol from your <Link to="/roadmap" className="text-accent">roadmap</Link> to follow one alongside it.
          </p>
          <TrackGrid tracks={electives} progress={progress.data} />
        </section>
      )}
    </div>
  );
}

function TrackGrid({ tracks, progress }: { tracks: TrackOverview[]; progress: ProgressSummary | undefined }) {
  return (
    <div className="grid gap-3 sm:grid-cols-2 lg:grid-cols-3">
      {tracks.map((t) => {
        const tp = progress?.per_track.find((x) => x.track_slug === t.slug);
        return (
          <Link key={t.slug} to={`/learn/${t.slug}`} className="flex flex-col rounded-xl border border-line bg-elev p-4 hover:border-accent/60" data-testid="track-card">
            <div className="flex items-center gap-2">
              <TrackIcon name={t.icon} className="h-5 w-5 text-accent" />
              <span className="font-medium">{t.title}</span>
            </div>
            <p className="mt-2 flex-1 text-sm text-muted">{t.description}</p>
            <p className="mt-3 text-xs text-muted">
              {trackSummary(t.modules.length, t.lesson_count, t.estimated_hours)}
            </p>
            {tp && <Progress value={tp.completed} max={t.lesson_count} className="mt-2" />}
          </Link>
        );
      })}
    </div>
  );
}

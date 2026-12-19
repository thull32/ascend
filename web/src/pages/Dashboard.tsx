import { Flame, Trophy } from "lucide-react";
import { Link, Navigate } from "react-router";
import { useAuth } from "../lib/auth";
import { useCurriculum, useDaily, useDismissNewBadges, useProgress, useRoadmap } from "../lib/queries";
import { Card, ErrorBox, PageTitle, Progress, Spinner } from "../components/ui";
import { ActivityCalendar, Badges, freezeNote, paceText, TodayCard, WeakSpots } from "../components/Daily";
import { addDays } from "../lib/days";
import { formatHours } from "../lib/utils";

export default function Dashboard() {
  const { user } = useAuth();
  const progress = useProgress();
  const roadmap = useRoadmap();
  const curriculum = useCurriculum();
  const daily = useDaily();
  const dismissBadges = useDismissNewBadges();
  if (user && !user.onboarded) return <Navigate to="/onboarding" replace />;
  if (!progress.data || !roadmap.data || !curriculum.data) return <Spinner className="mt-20" />;
  const p = progress.data;
  const r = roadmap.data;
  // The learner's path: the core tracks and the electives they joined. The
  // lesson totals above count the same (GET /api/progress).
  const enrolled = new Set(r.electives.filter((e) => e.enrolled).map((e) => e.track_slug));
  const tracks = curriculum.data.tracks.filter((t) => !t.elective || enrolled.has(t.slug));
  const streak = daily.data?.streak.days ?? p.streak_days;
  const note = daily.data ? freezeNote(daily.data, addDays(daily.data.day, -1)) : null;
  const pace = daily.data ? (
    <>
      {paceText(daily.data.pace)}
      {daily.data.pace.actual_hours_per_week !== null ? <span className="block">Your pace counts the time you spend working in the app.</span> : null}
    </>
  ) : (
    <>
      {formatHours(r.remaining_hours)} of the roadmap remaining · about {Math.ceil(r.weeks_at_current_pace)} weeks at your planned {user?.weekly_hours} h a week
    </>
  );
  return (
    <div>
      <PageTitle title={`Hi ${user?.display_name}.`} subtitle={`Target: ${user?.target_level ?? "senior"} at ${user?.target_company ?? "a top-tier company"} · ${user?.weekly_hours} h/week`} />
      <div className="grid gap-4 lg:grid-cols-3">
        {daily.data ? (
          <TodayCard daily={daily.data} footer={pace} />
        ) : (
          <Card className="lg:col-span-2">
            <h2 className="text-sm font-medium text-muted">Today</h2>
            {daily.error ? <ErrorBox error={daily.error} className="mt-2" /> : <Spinner className="mt-6" />}
            <p className="mt-4 text-xs text-muted">{pace}</p>
          </Card>
        )}
        <Card>
          <div className="flex items-center gap-4">
            <div>
              <div className="flex items-center gap-1 text-2xl font-semibold">
                <Flame className="h-5 w-5 text-warn" aria-hidden /> {streak}
              </div>
              <div className="text-xs text-muted">day streak</div>
            </div>
            <div>
              <div className="flex items-center gap-1 text-2xl font-semibold">
                <Trophy className="h-5 w-5 text-accent" /> {p.xp}
              </div>
              <div className="text-xs text-muted">XP</div>
            </div>
          </div>
          {note ? <p className="mt-2 text-xs text-muted">{note}</p> : null}
          {daily.data && daily.data.streak.longest > streak ? <p className="mt-1 text-xs text-muted">Longest: {daily.data.streak.longest} days</p> : null}
          <dl className="mt-4 space-y-2 text-sm">
            <Stat label="Lessons read" value={`${p.lessons_completed} / ${p.lessons_total}`} />
            <Stat label="Problems solved" value={`${p.problems_solved} / ${p.problems_total}`} />
            <Stat label="Quizzes passed" value={String(p.quizzes_passed)} />
          </dl>
        </Card>
      </div>
      {daily.data ? (
        <>
          {daily.data.weak.length > 0 ? (
            <div className="mt-4">
              <WeakSpots weak={daily.data.weak} />
            </div>
          ) : null}
          <div className="mt-4">
            <ActivityCalendar daily={daily.data} />
          </div>
          <div className="mt-8">
            <Badges badges={daily.data.badges} onDismiss={dismissBadges} />
          </div>
        </>
      ) : null}
      <h2 className="mb-3 mt-8 text-lg font-semibold">Reading progress by track</h2>
      <div className="grid gap-3 sm:grid-cols-2 lg:grid-cols-3">
        {tracks.map((t) => {
          const tp = p.per_track.find((x) => x.track_slug === t.slug);
          return (
            <Link key={t.slug} to={`/learn/${t.slug}`} className="rounded-xl border border-line bg-elev p-4 hover:border-accent/60">
              <div className="flex items-baseline justify-between">
                <span className="font-medium">{t.title}</span>
                <span className="text-xs text-muted">
                  {tp?.completed ?? 0}/{t.lesson_count}
                </span>
              </div>
              <Progress value={tp?.completed ?? 0} max={t.lesson_count} className="mt-2" />
            </Link>
          );
        })}
      </div>
    </div>
  );
}

function Stat({ label, value }: { label: string; value: string }) {
  return (
    <div className="flex justify-between">
      <dt className="text-muted">{label}</dt>
      <dd className="font-medium">{value}</dd>
    </div>
  );
}

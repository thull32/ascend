// The dashboard's daily pieces: the Today card (goal ring and plan), the
// activity calendar and the badges. Data comes from GET /api/daily.
import { Award, BookOpen, CheckCircle2, Circle, Code2, Lock, Repeat, RotateCcw, X } from "lucide-react";
import type { ReactNode } from "react";
import { Link } from "react-router";
import { calendarGrid, describeDue, formatDay, type CalendarCell } from "../lib/days";
import type { CodeAgainPlan, Daily, DailyBadge, LessonPlan, Pace, WeakLesson } from "../lib/types";
import { cn, difficultyColor, formatHours } from "../lib/utils";
import { Badge, Card } from "./ui";

const plural = (n: number, one: string, many = `${one}s`) => `${n} ${n === 1 ? one : many}`;

/** Minutes studied today against the goal, as a ring. */
export function GoalRing({ minutes, goal, met }: { minutes: number; goal: number; met: boolean }) {
  const r = 40;
  const length = 2 * Math.PI * r;
  const share = goal > 0 ? Math.min(1, minutes / goal) : 0;
  const label = met ? `Daily goal met: ${minutes} of ${goal} minutes today` : `${minutes} of ${goal} minutes today`;
  return (
    <div className="relative h-28 w-28 shrink-0" role="img" aria-label={label}>
      <svg viewBox="0 0 100 100" className="h-full w-full -rotate-90" aria-hidden>
        <circle cx="50" cy="50" r={r} fill="none" strokeWidth="9" className="stroke-elev-2" />
        <circle
          cx="50"
          cy="50"
          r={r}
          fill="none"
          strokeWidth="9"
          strokeLinecap="round"
          strokeDasharray={length}
          strokeDashoffset={length * (1 - share)}
          className={cn("transition-[stroke-dashoffset] duration-500", met ? "stroke-success" : "stroke-accent")}
        />
      </svg>
      <div className="absolute inset-0 flex flex-col items-center justify-center text-center" aria-hidden>
        {met ? <CheckCircle2 className="mb-0.5 h-4 w-4 text-success" /> : null}
        <span className="text-lg font-semibold leading-none">{minutes}</span>
        <span className="mt-0.5 text-[11px] text-muted">of {goal} min</span>
      </div>
    </div>
  );
}

/** One step of today's plan. */
function PlanRow({ to, icon, label, detail, done, muted, testId }: { to?: string; icon: ReactNode; label: string; detail: ReactNode; done?: boolean; muted?: boolean; testId?: string }) {
  const body = (
    <>
      <span className={cn("mt-0.5 shrink-0", muted ? "text-muted" : "text-accent")} aria-hidden>
        {icon}
      </span>
      <span className="min-w-0 flex-1">
        <span className="block text-xs text-muted">{label}</span>
        <span className={cn("block text-sm", muted && "text-muted")}>{detail}</span>
      </span>
      {done ? (
        <span className="flex shrink-0 items-center gap-1 text-xs font-medium text-success">
          <CheckCircle2 className="h-4 w-4" aria-hidden /> Done
        </span>
      ) : to ? (
        <Circle className="mt-0.5 h-4 w-4 shrink-0 text-line" aria-hidden />
      ) : null}
    </>
  );
  const cls = "flex items-start gap-3 rounded-lg border border-line px-3 py-2.5";
  return to ? (
    <Link to={to} className={cn(cls, "hover:border-accent/60 hover:bg-elev-2")} data-testid={testId}>
      {body}
    </Link>
  ) : (
    <div className={cls}>{body}</div>
  );
}

/** Where a lesson step opens: at the section to continue at, if any. */
export function lessonLink(lesson: LessonPlan): string {
  return lesson.continue_at ? `/learn/${lesson.slug}#${lesson.continue_at.id}` : `/learn/${lesson.slug}`;
}

/** "Continue at <section> · next section about 8 min · 31 min left". Minutes
 *  only when the lesson states its length. */
export function continueText(lesson: LessonPlan): string | null {
  if (!lesson.continue_at) return null;
  const parts = [`Continue at ${lesson.continue_at.title}`];
  if (lesson.minutes > 0) parts.push(`next section about ${lesson.next_section_minutes} min`, `${lesson.minutes_left} min left`);
  return parts.join(" · ");
}

function LessonDetail({ lesson }: { lesson: LessonPlan }) {
  const resume = continueText(lesson);
  return (
    <>
      {lesson.title}
      <span className="text-xs text-muted">
        {" "}
        · {lesson.module_title}
        {lesson.minutes > 0 && !resume ? ` · ${lesson.minutes} min` : ""}
      </span>
      {resume ? <span className="block text-xs text-muted">{resume}</span> : null}
    </>
  );
}

/** The roadmap's remaining hours at the planned pace and, once there are
 *  study minutes, at the pace actually kept. */
export function paceText(pace: Pace): string {
  const weeks = (w: number) => plural(Math.max(1, Math.ceil(w)), "week");
  const remaining = `${formatHours(pace.remaining_hours)} of the roadmap remaining`;
  if (pace.remaining_hours <= 0) return remaining;
  const parts = [remaining];
  if (pace.weeks_at_planned !== null) parts.push(`about ${weeks(pace.weeks_at_planned)} at your planned ${pace.planned_hours_per_week} h a week`);
  if (pace.weeks_at_actual !== null && pace.actual_hours_per_week !== null) {
    const span = pace.measured_days >= 28 ? "over the last 4 weeks" : "so far";
    const perWeek = pace.actual_hours_per_week >= 0.1 ? `${pace.actual_hours_per_week} h` : "under 0.1 h";
    parts.push(`about ${weeks(pace.weeks_at_actual)} at your pace ${span} (${perWeek} a week)`);
  }
  return parts.join(" · ");
}

/** A solved problem due to be solved again, or the one solved again today. */
function SolveAgainRow({ plan, today }: { plan: CodeAgainPlan; today: string }) {
  const ago = plan.days_since_solved;
  const others = plan.done ? 0 : plan.due_count - 1;
  return (
    <PlanRow
      to={plan.path}
      testId="solve-again"
      icon={<Repeat className="h-4 w-4" />}
      label="Solve again"
      done={plan.done}
      detail={
        <span className="flex flex-wrap items-center gap-x-2 gap-y-1">
          <span>{plan.title}</span>
          <Badge className={difficultyColor(plan.difficulty)}>{plan.difficulty}</Badge>
          <span className="text-xs text-muted">
            {plan.done && plan.comes_back
              ? `solved again, back ${describeDue(today, plan.comes_back)}`
              : ago != null
                ? `last solved ${ago === 1 ? "yesterday" : `${ago} days ago`}`
                : "solved before"}
            {others > 0 ? `, ${others} more due` : ""}
          </span>
        </span>
      }
    />
  );
}

/** Lessons whose review questions the learner keeps missing. Nothing when
 *  there are none. */
export function WeakSpots({ weak }: { weak: WeakLesson[] }) {
  if (weak.length === 0) return null;
  return (
    <Card>
      <h2 className="font-medium" id="weak-heading">
        Worth another look
      </h2>
      <p className="mt-1 text-xs text-muted">The lessons whose review questions you have missed most. Rereading one can make its questions stick.</p>
      <ul className="mt-3 space-y-2 text-sm" aria-labelledby="weak-heading">
        {weak.map((w) => (
          <li key={w.slug}>
            <Link to={`/learn/${w.slug}`} className="group flex flex-wrap items-baseline gap-x-2">
              <span className="text-accent group-hover:underline">{w.title}</span>{" "}
              <span className="text-xs text-muted">
                missed {plural(w.misses, "time")} across {plural(w.questions, "question")}
              </span>
            </Link>
          </li>
        ))}
      </ul>
    </Card>
  );
}

export function TodayCard({ daily, footer }: { daily: Daily; footer?: ReactNode }) {
  const { review, code, code_again, elective_code, lesson, electives } = daily;
  const remaining = daily.goal_minutes - daily.minutes;
  return (
    <Card className="lg:col-span-2">
      <div className="flex items-baseline justify-between gap-2">
        <h2 className="text-sm font-medium text-muted">Today</h2>
        <span className="text-xs text-muted">{formatDay(daily.day, { year: false })}</span>
      </div>
      <div className="mt-3 flex flex-col gap-5 sm:flex-row sm:items-center">
        <div className="flex items-center gap-4 sm:flex-col sm:gap-2">
          <GoalRing minutes={daily.minutes} goal={daily.goal_minutes} met={daily.goal_met} />
          <p className="max-w-[9rem] text-xs text-muted sm:text-center">
            {daily.goal_met ? "Goal met for today." : remaining > 0 ? `${plural(remaining, "minute")} to your goal.` : "Almost there."}
          </p>
        </div>
        <div className="min-w-0 flex-1 space-y-2">
          {review.remaining > 0 ? (
            <PlanRow
              to="/review"
              icon={<RotateCcw className="h-4 w-4" />}
              label="Review"
              detail={review.done > 0 ? `${plural(review.remaining, "question")} left, ${review.done} answered` : `${plural(review.remaining, "question")} waiting`}
            />
          ) : review.done > 0 ? (
            <PlanRow to="/review" icon={<RotateCcw className="h-4 w-4" />} label="Review" detail={`${plural(review.done, "question")} answered`} done />
          ) : (
            <PlanRow to="/review" icon={<RotateCcw className="h-4 w-4" />} label="Review" detail="Nothing due yet" muted />
          )}
          {code ? (
            <PlanRow
              to={code.path}
              icon={<Code2 className="h-4 w-4" />}
              label="Code"
              done={code.attempted}
              detail={
                <span className="flex flex-wrap items-center gap-x-2 gap-y-1">
                  <span>{code.title}</span>
                  {code.difficulty ? <Badge className={difficultyColor(code.difficulty)}>{code.difficulty}</Badge> : null}
                  {code.attempted ? <span className="text-xs text-muted">{code.passed ? "solved" : "attempted, not passing yet"}</span> : null}
                </span>
              }
            />
          ) : code_again ? null : (
            <PlanRow icon={<Code2 className="h-4 w-4" />} label="Code" detail="Nothing new to solve. Solved problems come back here when they are due again." muted />
          )}
          {code_again ? <SolveAgainRow plan={code_again} today={daily.day} /> : null}
          {elective_code.map((e) => (
            <PlanRow
              key={e.track_slug}
              to={e.path}
              icon={<Code2 className="h-4 w-4" />}
              label={`Code · ${e.track_title}`}
              done={e.attempted}
              detail={
                <span className="flex flex-wrap items-center gap-x-2 gap-y-1">
                  <span>{e.title}</span>
                  <span className="text-xs text-muted">{e.attempted ? (e.passed ? "solved" : "attempted, not passing yet") : e.lesson_title}</span>
                </span>
              }
            />
          ))}
          {lesson ? (
            <PlanRow
              to={lessonLink(lesson)}
              testId="continue"
              icon={<BookOpen className="h-4 w-4" />}
              label="Read"
              done={lesson.done}
              detail={<LessonDetail lesson={lesson} />}
            />
          ) : (
            <PlanRow
              icon={<BookOpen className="h-4 w-4" />}
              label="Read"
              detail="You have finished the reading roadmap. Try unfamiliar problems or a mock interview to check your readiness."
              muted
            />
          )}
          {electives.map((e) => (
            <PlanRow
              key={e.track_slug}
              to={lessonLink(e)}
              icon={<BookOpen className="h-4 w-4" />}
              label={`Read · ${e.track_title}`}
              done={e.done}
              detail={<LessonDetail lesson={e} />}
            />
          ))}
        </div>
      </div>
      {footer ? <div className="mt-4 text-xs text-muted">{footer}</div> : null}
    </Card>
  );
}

/** A note under the streak about the forgiven day. Today counts as active
 *  once its calendar entry has a completed step. */
export function freezeNote(daily: Daily, yesterday: string): string | null {
  const s = daily.streak;
  if (s.frozen.includes(yesterday)) {
    const activeToday = daily.calendar.some((d) => d.day === daily.day && d.active);
    return activeToday
      ? "You missed yesterday, but it was forgiven and your streak carried on."
      : "Yesterday was forgiven. Complete a step today to keep the streak.";
  }
  if (s.days > 0 && s.freeze_available) return "Miss a day and the streak survives: one missed day a week is forgiven.";
  return null;
}

const CELL: Record<CalendarCell["state"], string> = {
  empty: "bg-elev-2",
  studied: "bg-accent/25",
  active: "bg-accent",
  goal: "bg-success",
  frozen: "border border-dashed border-accent",
  future: "",
};

function activeShade(minutes: number): string {
  if (minutes >= 30) return "opacity-100";
  if (minutes >= 15) return "opacity-80";
  if (minutes >= 5) return "opacity-60";
  return "opacity-45";
}

function Cell({ cell }: { cell: CalendarCell }) {
  if (cell.state === "future") return <span className="h-3 w-3" aria-hidden />;
  return (
    <span
      role="img"
      aria-label={cell.label}
      title={cell.label}
      className={cn("flex h-3 w-3 items-center justify-center rounded-[3px]", CELL[cell.state], cell.state === "active" && activeShade(cell.minutes))}
    >
      {cell.state === "goal" ? <span className="h-1 w-1 rounded-full bg-bg" /> : null}
    </span>
  );
}

const ROW_LABELS = ["Mon", "", "Wed", "", "Fri", "", ""];

export function ActivityCalendar({ daily }: { daily: Daily }) {
  const columns = calendarGrid(daily.day, daily.calendar);
  const cells = columns.flat();
  const active = cells.filter((c) => c.active).length;
  const goal = cells.filter((c) => c.state === "goal").length;
  const month = (day: string) => new Intl.DateTimeFormat(undefined, { timeZone: "UTC", month: "short" }).format(new Date(`${day}T00:00:00Z`));
  return (
    <Card>
      <div className="flex flex-wrap items-baseline justify-between gap-2">
        <h2 className="font-medium">Activity</h2>
        <p className="text-xs text-muted">
          Last 18 weeks: {plural(active, "day")} with a completed step, goal met on {plural(goal, "day")}
        </p>
      </div>
      <div className="mt-3 overflow-x-auto">
        <div className="inline-flex gap-2">
          <div className="grid grid-rows-[auto_repeat(7,0.75rem)] gap-[3px] text-[10px] leading-3 text-muted" aria-hidden>
            <span className="h-3" />
            {ROW_LABELS.map((l, i) => (
              <span key={i}>{l}</span>
            ))}
          </div>
          <div className="flex gap-[3px]" role="group" aria-label="Activity over the last 18 weeks, one column per week">
            {columns.map((col, i) => {
              const first = col.find((c) => c.day.endsWith("-01")) ?? (i === 0 ? col[0] : undefined);
              return (
                <div key={i} className="flex flex-col gap-[3px]">
                  <span className="h-3 w-3 overflow-visible whitespace-nowrap text-[10px] leading-3 text-muted" aria-hidden>
                    {first ? month(first.day) : ""}
                  </span>
                  {col.map((c) => (
                    <Cell key={c.day} cell={c} />
                  ))}
                </div>
              );
            })}
          </div>
        </div>
      </div>
      <ul className="mt-3 flex flex-wrap gap-x-4 gap-y-1 text-xs text-muted">
        <Legend state="empty">Nothing</Legend>
        <Legend state="studied">Studied, no step finished</Legend>
        <Legend state="active">Completed a step</Legend>
        <Legend state="goal">Goal met</Legend>
        <Legend state="frozen">Missed, forgiven</Legend>
      </ul>
    </Card>
  );
}

function Legend({ state, children }: { state: CalendarCell["state"]; children: ReactNode }) {
  return (
    <li className="flex items-center gap-1.5">
      <span className={cn("flex h-3 w-3 items-center justify-center rounded-[3px]", CELL[state])} aria-hidden>
        {state === "goal" ? <span className="h-1 w-1 rounded-full bg-bg" /> : null}
      </span>
      {children}
    </li>
  );
}

function earnedOn(iso: string): string {
  return new Intl.DateTimeFormat(undefined, { day: "numeric", month: "short", year: "numeric" }).format(new Date(iso));
}

export function Badges({ badges, onDismiss }: { badges: DailyBadge[]; onDismiss: () => void }) {
  const earned = badges.filter((b) => b.earned_at).sort((a, b) => (b.earned_at ?? "").localeCompare(a.earned_at ?? ""));
  const locked = badges.filter((b) => !b.earned_at);
  const fresh = badges.filter((b) => b.new && b.earned_at);
  return (
    <section aria-labelledby="badges-heading">
      <h2 id="badges-heading" className="mb-3 text-lg font-semibold">
        Badges
      </h2>
      <div role="status">
        {fresh.length > 0 ? (
          <div className="mb-3 flex items-start gap-3 rounded-xl border border-success/50 bg-success/10 px-4 py-3 text-sm">
            <Award className="mt-0.5 h-5 w-5 shrink-0 text-success" aria-hidden />
            <p className="flex-1">
              New {fresh.length === 1 ? "badge" : "badges"}: <strong>{fresh.map((b) => b.title).join(", ")}</strong>.
            </p>
            <button type="button" onClick={onDismiss} className="rounded p-0.5 text-muted hover:bg-elev-2 hover:text-fg" aria-label="Dismiss">
              <X className="h-4 w-4" />
            </button>
          </div>
        ) : null}
      </div>
      {earned.length > 0 ? (
        <ul className="grid gap-3 sm:grid-cols-2 lg:grid-cols-4">
          {earned.map((b) => (
            <li key={b.id} className={cn("flex items-start gap-3 rounded-xl border border-line bg-elev p-3", b.new && "border-success ring-2 ring-success/40")}>
              <Award className="mt-0.5 h-5 w-5 shrink-0 text-warn" aria-hidden />
              <div className="min-w-0">
                <p className="text-sm font-medium">
                  {b.title} {b.new ? <Badge className="ml-1 text-success">New</Badge> : null}
                </p>
                <p className="text-xs text-muted">{b.description}</p>
                <p className="mt-1 text-xs text-muted">Earned {earnedOn(b.earned_at as string)}</p>
              </div>
            </li>
          ))}
        </ul>
      ) : (
        <p className="text-sm text-muted">No badges yet. Your first comes with your first finished lesson, solved problem or met goal.</p>
      )}
      {locked.length > 0 ? (
        <>
          <h3 className="mb-2 mt-5 text-sm font-medium text-muted">Still to earn</h3>
          <ul className="grid gap-2 sm:grid-cols-2 lg:grid-cols-4">
            {locked.map((b) => (
              <li key={b.id} className="flex items-start gap-2 rounded-lg border border-dashed border-line px-3 py-2 text-muted">
                <Lock className="mt-0.5 h-3.5 w-3.5 shrink-0" aria-hidden />
                <div className="min-w-0">
                  <p className="text-xs font-medium">
                    {b.title}
                    <span className="sr-only">, not earned yet</span>
                  </p>
                  <p className="text-xs">{b.description}</p>
                </div>
              </li>
            ))}
          </ul>
        </>
      ) : null}
    </section>
  );
}

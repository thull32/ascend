// Calendar days as the server sends them ("YYYY-MM-DD", the learner's local
// day). The arithmetic runs in UTC so the browser's own zone and clock never
// shift a day: "today" always comes from the server.
import type { CalendarDay } from "./types";

const DAY_MS = 86_400_000;

function toMs(day: string): number {
  const [y = 1970, m = 1, d = 1] = day.split("-").map(Number);
  return Date.UTC(y, m - 1, d);
}

function fromMs(ms: number): string {
  return new Date(ms).toISOString().slice(0, 10);
}

export function addDays(day: string, n: number): string {
  return fromMs(toMs(day) + n * DAY_MS);
}

/** Whole days from `from` to `to` (negative when `to` is earlier). */
export function daysBetween(from: string, to: string): number {
  return Math.round((toMs(to) - toMs(from)) / DAY_MS);
}

/** Monday 0 to Sunday 6. */
export function weekday(day: string): number {
  return (new Date(toMs(day)).getUTCDay() + 6) % 7;
}

/** "Mon 14 Dec 2026", or without the weekday and year when asked. */
export function formatDay(day: string, opts: { weekday?: boolean; year?: boolean } = {}): string {
  const { weekday: wd = true, year = true } = opts;
  return new Intl.DateTimeFormat(undefined, {
    timeZone: "UTC",
    weekday: wd ? "short" : undefined,
    day: "numeric",
    month: "short",
    year: year ? "numeric" : undefined,
  }).format(new Date(toMs(day)));
}

/** When a review question comes back, from today. */
export function describeDue(today: string | undefined, due: string): string {
  if (today) {
    const n = daysBetween(today, due);
    if (n <= 0) return "later today";
    if (n === 1) return "tomorrow";
    if (n < 14) return `in ${n} days`;
  }
  return `on ${formatDay(due, { weekday: false })}`;
}

export type CellState = "empty" | "studied" | "active" | "goal" | "frozen" | "future";

export interface CalendarCell {
  day: string;
  state: CellState;
  /** A completed step that day (whatever the state shows). */
  active: boolean;
  minutes: number;
  /** Text for screen readers and the tooltip. */
  label: string;
}

/** The activity calendar: `weeks` columns of seven days, Monday first, the
 *  last column holding `today`. Days after today are "future" placeholders
 *  so every column is full. `days` is the server's sparse list; a day not
 *  in it is empty. */
export function calendarGrid(today: string, days: CalendarDay[], weeks = 18): CalendarCell[][] {
  const byDay = new Map(days.map((d) => [d.day, d]));
  const start = addDays(today, -weekday(today) - (weeks - 1) * 7);
  const columns: CalendarCell[][] = [];
  for (let w = 0; w < weeks; w++) {
    const column: CalendarCell[] = [];
    for (let i = 0; i < 7; i++) {
      const day = addDays(start, w * 7 + i);
      column.push(cell(day, daysBetween(today, day) > 0 ? undefined : byDay.get(day) ?? null));
    }
    columns.push(column);
  }
  return columns;
}

function cell(day: string, d: CalendarDay | null | undefined): CalendarCell {
  const date = formatDay(day);
  if (d === undefined) return { day, state: "future", active: false, minutes: 0, label: date };
  const minutes = d?.minutes ?? 0;
  const parts: string[] = [];
  let state: CellState = "empty";
  if (d?.goal_met) {
    state = "goal";
    parts.push("goal met");
  } else if (d?.active) {
    state = "active";
  } else if (d?.frozen) {
    state = "frozen";
    parts.push("missed, forgiven by the streak");
  } else if (minutes > 0) {
    state = "studied";
  }
  if (d?.active) parts.push("completed a step");
  if (minutes > 0) parts.push(minutes === 1 ? "1 minute of study" : `${minutes} minutes of study`);
  if (parts.length === 0) parts.push("nothing recorded");
  return { day, state, active: !!d?.active, minutes, label: `${date}: ${parts.join(", ")}` };
}

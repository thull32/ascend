import { describe, expect, it } from "vitest";
import { addDays, calendarGrid, daysBetween, describeDue, weekday, type CalendarCell } from "./days";
import type { CalendarDay } from "./types";

const day = (d: string, over: Partial<CalendarDay> = {}): CalendarDay => ({ day: d, minutes: 0, active: false, goal_met: false, frozen: false, ...over });

describe("day arithmetic", () => {
  it("adds days across months, years and leap days", () => {
    expect(addDays("2026-12-31", 1)).toBe("2027-01-01");
    expect(addDays("2028-03-01", -1)).toBe("2028-02-29");
    expect(daysBetween("2026-12-12", "2027-01-01")).toBe(20);
  });

  it("numbers weekdays from Monday", () => {
    expect(weekday("2026-12-14")).toBe(0); // Monday
    expect(weekday("2026-12-12")).toBe(5); // Saturday
    expect(weekday("2026-12-13")).toBe(6); // Sunday
  });

  it("says when a question comes back", () => {
    expect(describeDue("2026-12-12", "2026-12-13")).toBe("tomorrow");
    expect(describeDue("2026-12-12", "2026-12-16")).toBe("in 4 days");
    expect(describeDue("2026-12-12", "2027-02-14")).toMatch(/^on /);
  });
});

describe("calendarGrid", () => {
  // A Saturday: the last column runs Monday 7th to Sunday 13th.
  const today = "2026-12-12";

  it("lays out 18 weeks, Monday first, ending in today's week", () => {
    const grid = calendarGrid(today, []);
    expect(grid).toHaveLength(18);
    expect(grid.every((c) => c.length === 7)).toBe(true);
    const first = grid[0]![0]!.day;
    expect(first).toBe("2026-08-10");
    expect(weekday(first)).toBe(0);
    const last = grid[17]!;
    expect(last[0]!.day).toBe("2026-12-07");
    expect(last[5]).toMatchObject({ day: today, state: "empty" });
    expect(last[6]).toMatchObject({ day: "2026-12-13", state: "future" });
    // Stays inside the server's 126-day window.
    expect(daysBetween(first, today)).toBeLessThan(126);
  });

  it("keeps the four states apart, in words as well as in state", () => {
    const grid = calendarGrid(today, [
      day("2026-12-08", { active: true, minutes: 4 }),
      day("2026-12-09", { frozen: true }),
      day("2026-12-10", { active: true, goal_met: true, minutes: 20 }),
      day("2026-12-11", { minutes: 3 }),
    ]);
    const week = grid[17]!;
    const [mon, tue, wed, thu, fri] = week as [CalendarCell, CalendarCell, CalendarCell, CalendarCell, CalendarCell];
    expect(week.slice(0, 5).map((c) => c.state)).toEqual(["empty", "active", "frozen", "goal", "studied"]);
    expect(mon.label).toMatch(/nothing recorded$/);
    expect(tue.label).toMatch(/completed a step, 4 minutes of study$/);
    expect(wed.label).toMatch(/forgiven/);
    expect(thu.label).toMatch(/goal met, completed a step, 20 minutes of study$/);
    expect(fri.label).toMatch(/: 3 minutes of study$/);
    expect(new Set(week.slice(0, 4).map((c) => c.label.split(": ")[1])).size).toBe(4);
  });

  it("ignores days outside the grid and the browser's own clock", () => {
    const grid = calendarGrid("2026-01-04", [day("2025-01-01", { active: true }), day("2026-01-05", { active: true })]);
    const cells = grid.flat();
    expect(cells.some((c) => c.state === "active")).toBe(false);
    expect(cells.at(-1)).toMatchObject({ day: "2026-01-04", state: "empty" });
  });
});

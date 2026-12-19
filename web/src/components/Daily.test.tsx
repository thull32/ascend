import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { MemoryRouter } from "react-router";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { Daily } from "../lib/types";
import { ActivityCalendar, Badges, freezeNote, paceText, TodayCard } from "./Daily";

/** A lesson step not yet started. */
const UNREAD = { continue_at: null, sections_reached: 0, sections_total: 3, minutes_left: 12, next_section_minutes: 4, done: false };

const daily = (over: Partial<Daily> = {}): Daily => ({
  day: "2026-12-12",
  goal_minutes: 15,
  minutes: 6,
  goal_met: false,
  streak: { days: 3, longest: 5, frozen: [], freeze_available: true },
  review: { done: 0, remaining: 4 },
  code: { kind: "problem", slug: "two-sum", title: "Two Sum", difficulty: "easy", path: "/practice/two-sum", attempted: false, passed: false, again: false },
  lesson: { slug: "basics/intro/hello", title: "Hello", module_title: "Intro", minutes: 12, ...UNREAD },
  electives: [],
  calendar: [{ day: "2026-12-10", minutes: 20, active: true, goal_met: true, frozen: false }],
  badges: [
    { id: "goal-1", title: "First full day", description: "Met your daily goal", earned_at: "2026-12-10T09:00:00Z", new: true },
    { id: "goal-10", title: "Ten full days", description: "Met your daily goal on 10 days", earned_at: null, new: false },
  ],
  pace: { planned_hours_per_week: 8, actual_hours_per_week: null, measured_days: 28, remaining_hours: 20, weeks_at_planned: 2.5, weeks_at_actual: null },
  ...over,
});

afterEach(cleanup);

describe("the Today card", () => {
  it("names the minutes in words and links each step", () => {
    render(<TodayCard daily={daily()} />, { wrapper: MemoryRouter });
    expect(screen.getByRole("img", { name: "6 of 15 minutes today" })).toBeTruthy();
    expect(screen.getByRole("link", { name: /4 questions waiting/ }).getAttribute("href")).toBe("/review");
    expect(screen.getByRole("link", { name: /Two Sum/ }).getAttribute("href")).toBe("/practice/two-sum");
    expect(screen.getByTestId("continue").getAttribute("href")).toBe("/learn/basics/intro/hello");
    expect(screen.queryByText("Done")).toBeNull();
  });

  it("ticks what is done and says when the goal is met", () => {
    const d = daily({
      minutes: 15,
      goal_met: true,
      review: { done: 8, remaining: 0 },
      code: { ...daily().code!, attempted: true, passed: true },
    });
    render(<TodayCard daily={d} />, { wrapper: MemoryRouter });
    expect(screen.getByRole("img", { name: /Daily goal met/ })).toBeTruthy();
    expect(screen.getAllByText("Done")).toHaveLength(2);
    expect(screen.getByText("solved")).toBeTruthy();
  });

  it("offers each enrolled elective's next lesson after the core one", () => {
    const electives = [
      { track_slug: "rust", track_title: "Rust", slug: "rust/errors/question-mark", title: "The ? operator", module_title: "Errors", minutes: 25, ...UNREAD },
      { track_slug: "go", track_title: "Go", slug: "go/concurrency/goroutines", title: "Goroutine lifetimes", module_title: "Concurrency", minutes: 0, ...UNREAD },
    ];
    render(<TodayCard daily={daily({ electives })} />, { wrapper: MemoryRouter });
    const rust = screen.getByRole("link", { name: /Read · Rust.*The \? operator.*Errors · 25 min/ });
    expect(rust.getAttribute("href")).toBe("/learn/rust/errors/question-mark");
    const go = screen.getByRole("link", { name: /Read · Go.*Goroutine lifetimes/ });
    expect(go.textContent).not.toContain("min");
    expect(screen.getByTestId("continue").getAttribute("href")).toBe("/learn/basics/intro/hello");
    // The core lesson comes first.
    const links = screen.getAllByRole("link").map((l) => l.getAttribute("href"));
    expect(links.indexOf("/learn/basics/intro/hello")).toBeLessThan(links.indexOf("/learn/rust/errors/question-mark"));
  });

  it("explains an empty review", () => {
    render(<TodayCard daily={daily({ review: { done: 0, remaining: 0 } })} />, { wrapper: MemoryRouter });
    expect(screen.getByText("Nothing due yet")).toBeTruthy();
  });

  it("continues a lesson at the section reached, and ticks it once read today", () => {
    const lesson = {
      ...daily().lesson!,
      minutes: 40,
      continue_at: { id: "the-write-path", title: "The write path" },
      sections_reached: 2,
      minutes_left: 31,
      next_section_minutes: 8,
    };
    const { rerender } = render(<TodayCard daily={daily({ lesson })} />, { wrapper: MemoryRouter });
    const link = screen.getByTestId("continue");
    expect(link.getAttribute("href")).toBe("/learn/basics/intro/hello#the-write-path");
    expect(link.textContent).toContain("Continue at The write path · next section about 8 min · 31 min left");
    expect(link.textContent).not.toContain("Done");
    rerender(<TodayCard daily={daily({ lesson: { ...lesson, done: true } })} />);
    expect(screen.getByTestId("continue").textContent).toContain("Done");
  });
});

describe("the pace line", () => {
  const pace = daily().pace;
  it("gives the planned pace alone until there are study minutes", () => {
    expect(paceText(pace)).toBe("20 h of the roadmap remaining · about 3 weeks at your planned 8 h a week");
  });

  it("adds the pace actually kept", () => {
    const kept = { ...pace, remaining_hours: 298.7, weeks_at_planned: 37.3, actual_hours_per_week: 2.1, weeks_at_actual: 142.2 };
    expect(paceText(kept)).toBe(
      "298.7 h of the roadmap remaining · about 38 weeks at your planned 8 h a week · about 143 weeks at your pace over the last 4 weeks (2.1 h a week)",
    );
    expect(paceText({ ...kept, measured_days: 10 })).toContain("at your pace so far (2.1 h a week)");
  });
});

describe("the streak note", () => {
  it("prefers yesterday's forgiven day to the free one", () => {
    expect(freezeNote(daily(), "2026-12-11")).toMatch(/one missed day a week/);
    const forgiven = { days: 3, longest: 3, frozen: ["2026-12-11"], freeze_available: false };
    expect(freezeNote(daily({ streak: forgiven }), "2026-12-11")).toBe("Yesterday was forgiven. Complete a step today to keep the streak.");
    expect(freezeNote(daily({ streak: { days: 0, longest: 3, frozen: [], freeze_available: false } }), "2026-12-11")).toBeNull();
  });

  it("does not ask for a step today once today has one", () => {
    const forgiven = { days: 11, longest: 11, frozen: ["2026-12-11"], freeze_available: false };
    const today = { day: "2026-12-12", minutes: 3, active: true, goal_met: false, frozen: false };
    expect(freezeNote(daily({ streak: forgiven, calendar: [today] }), "2026-12-11")).toBe(
      "You missed yesterday, but it was forgiven and your streak carried on.",
    );
    // Minutes alone are not a completed step.
    const studied = { ...today, active: false };
    expect(freezeNote(daily({ streak: forgiven, calendar: [studied] }), "2026-12-11")).toMatch(/^Yesterday was forgiven\. Complete a step today/);
  });
});

describe("the calendar and badges", () => {
  it("labels every past day", () => {
    render(<ActivityCalendar daily={daily()} />);
    const cells = screen.getAllByRole("img");
    // 17 full weeks and Monday to Saturday of this one.
    expect(cells).toHaveLength(17 * 7 + 6);
    expect(cells.filter((c) => /goal met/.test(c.getAttribute("aria-label") ?? ""))).toHaveLength(1);
  });

  it("highlights a new badge until dismissed", () => {
    const onDismiss = vi.fn();
    render(<Badges badges={daily().badges} onDismiss={onDismiss} />);
    expect(screen.getByRole("status").textContent).toContain("First full day");
    expect(screen.getByText(/not earned yet/)).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Dismiss" }));
    expect(onDismiss).toHaveBeenCalled();
  });
});

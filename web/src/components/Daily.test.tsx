import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { MemoryRouter } from "react-router";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { Daily } from "../lib/types";
import { ActivityCalendar, Badges, freezeNote, TodayCard } from "./Daily";

const daily = (over: Partial<Daily> = {}): Daily => ({
  day: "2026-12-12",
  goal_minutes: 15,
  minutes: 6,
  goal_met: false,
  streak: { days: 3, longest: 5, frozen: [], freeze_available: true },
  review: { done: 0, remaining: 4 },
  code: { kind: "problem", slug: "two-sum", title: "Two Sum", difficulty: "easy", path: "/practice/two-sum", attempted: false, passed: false, again: false },
  lesson: { slug: "basics/intro/hello", title: "Hello", module_title: "Intro", minutes: 12 },
  electives: [],
  calendar: [{ day: "2026-12-10", minutes: 20, active: true, goal_met: true, frozen: false }],
  badges: [
    { id: "goal-1", title: "First full day", description: "Met your daily goal", earned_at: "2026-12-10T09:00:00Z", new: true },
    { id: "goal-10", title: "Ten full days", description: "Met your daily goal on 10 days", earned_at: null, new: false },
  ],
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
      { track_slug: "rust", track_title: "Rust", slug: "rust/errors/question-mark", title: "The ? operator", module_title: "Errors", minutes: 25 },
      { track_slug: "go", track_title: "Go", slug: "go/concurrency/goroutines", title: "Goroutine lifetimes", module_title: "Concurrency", minutes: 0 },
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

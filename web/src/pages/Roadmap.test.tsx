// Elective tracks: kept apart from the phases on the curriculum page, and
// offered for enrolment on the roadmap.
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { MemoryRouter } from "react-router";
import { afterEach, describe, expect, it, vi } from "vitest";
import { ElectiveRow } from "./Roadmap";
import { groupTracks } from "./Learn";
import type { RoadmapElective, TrackOverview } from "../lib/types";

afterEach(cleanup);

const elective = (over: Partial<RoadmapElective> = {}): RoadmapElective => ({
  track_slug: "rust",
  track_title: "Rust",
  description: "Ownership, traits and async.",
  icon: "code",
  enrolled: false,
  estimated_hours: 12,
  lesson_count: 3,
  completed: 0,
  modules: [],
  next_lesson: null,
  ...over,
});

const row = (e: RoadmapElective, canEnrol = true, onEnrol = vi.fn()) => {
  render(
    <MemoryRouter>
      <ElectiveRow e={e} canEnrol={canEnrol} busy={false} onEnrol={onEnrol} />
    </MemoryRouter>,
  );
  return onEnrol;
};

describe("ElectiveRow", () => {
  it("offers enrolment and asks to enrol", () => {
    const onEnrol = row(elective());
    expect(screen.queryByText("Enrolled")).toBeNull();
    expect(screen.queryByRole("progressbar")).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "Enrol" }));
    expect(onEnrol).toHaveBeenCalledWith(true);
  });

  it("shows progress and the next lesson once enrolled, and can leave", () => {
    const onEnrol = row(elective({ enrolled: true, completed: 1, next_lesson: { slug: "rust/basics/traits", title: "Traits", module_title: "Basics" } }));
    expect(screen.getByText("Enrolled")).toBeTruthy();
    expect(screen.getByRole("progressbar").getAttribute("aria-valuenow")).toBe("33");
    expect(screen.getByRole("link", { name: "Continue: Traits →" }).getAttribute("href")).toBe("/learn/rust/basics/traits");
    fireEvent.click(screen.getByRole("button", { name: "Leave" }));
    expect(onEnrol).toHaveBeenCalledWith(false);
  });

  it("counts in the singular when there is one", () => {
    const one = { slug: "rust/errors", title: "Errors", track_slug: "rust", track_title: "Rust", description: "", estimated_hours: 0.5, lesson_count: 1, completed: 0, preference: "normal" as const, locked_by: [], first_incomplete_lesson: null };
    row(elective({ modules: [one], lesson_count: 1, estimated_hours: 0.5 }));
    expect(screen.getByText("1 module · 1 lesson · 30 min")).toBeTruthy();
    cleanup();
    row(elective({ modules: [one, { ...one, slug: "rust/traits" }], lesson_count: 0, estimated_hours: 0 }));
    expect(screen.getByText("2 modules · 0 lessons · 0 min")).toBeTruthy();
  });

  it("is busy while its change is in flight", () => {
    render(
      <MemoryRouter>
        <ElectiveRow e={elective()} canEnrol busy onEnrol={vi.fn()} />
      </MemoryRouter>,
    );
    expect((screen.getByRole("button", { name: "Enrol" }) as HTMLButtonElement).disabled).toBe(true);
  });

  it("has no control when signed out", () => {
    row(elective(), false);
    expect(screen.queryByRole("button")).toBeNull();
    expect(screen.getByRole("link", { name: "Rust" }).getAttribute("href")).toBe("/learn/rust");
  });
});

describe("groupTracks", () => {
  const track = (slug: string, phase: number | null): TrackOverview => ({
    slug,
    title: slug,
    description: "",
    icon: "book",
    phase,
    elective: phase === null,
    lesson_count: 1,
    estimated_hours: 1,
    modules: [],
  });

  it("keeps electives out of the phases, in curriculum order", () => {
    const { phases, electives } = groupTracks([track("a", 1), track("rust", null), track("b", 2), track("c", 1), track("go", null)]);
    expect([...phases.entries()].map(([p, ts]) => [p, ts.map((t) => t.slug)])).toEqual([
      [1, ["a", "c"]],
      [2, ["b"]],
    ]);
    expect(electives.map((t) => t.slug)).toEqual(["rust", "go"]);
  });
});

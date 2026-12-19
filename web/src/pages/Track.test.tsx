// An elective's own page: counts read in the singular when they are 1, and a
// signed-in learner can enrol and leave there as on the roadmap.
import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { MemoryRouter, Route, Routes } from "react-router";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { Curriculum, ProgressSummary, Roadmap, RoadmapElective, Track } from "../lib/types";

const mocks = vi.hoisted(() => ({
  get: vi.fn(),
  put: vi.fn(),
  user: { current: null as null | { id: string } },
}));

vi.mock("../lib/api", async (orig) => {
  const actual = await orig<typeof import("../lib/api")>();
  return { ...actual, api: { ...actual.api, get: mocks.get, put: mocks.put } };
});
vi.mock("../lib/auth", () => ({ useAuth: () => ({ user: mocks.user.current }) }));

import TrackPage from "./Track";
import Learn from "./Learn";
import { ApiError } from "../lib/api";
import { plural, trackSummary } from "../lib/utils";

const lesson = { slug: "rust/errors/values", title: "Errors as values", description: "", minutes: 30, difficulty: "medium" as const, tags: [], has_exercise: true, has_quiz: false, has_viz: false, order: 1 };

const TRACK: Track = {
  slug: "rust",
  title: "Rust, Idiomatically",
  description: "Rust the way reviewers expect.",
  icon: "code",
  phase: null,
  elective: true,
  lesson_count: 1,
  estimated_hours: 0.5,
  intro: "Intro.",
  modules: [{ slug: "rust/errors", track_slug: "rust", title: "Errors", description: "Errors and types.", order: 1, prerequisites: [], intro: "", lessons: [lesson], estimated_hours: 0.5 }],
};

const elective = (over: Partial<RoadmapElective> = {}): RoadmapElective => ({
  track_slug: "rust",
  track_title: TRACK.title,
  description: TRACK.description,
  icon: "code",
  enrolled: false,
  estimated_hours: 0.5,
  lesson_count: 1,
  completed: 0,
  modules: [],
  next_lesson: null,
  ...over,
});

const PROGRESS: ProgressSummary = {
  lessons_completed: 0,
  lessons_total: 1,
  lessons_in_progress: 0,
  problems_solved: 0,
  problems_total: 0,
  quizzes_passed: 0,
  streak_days: 0,
  xp: 0,
  completed_slugs: [],
  in_progress_slugs: [],
  solved_problem_slugs: [],
  module_preferences: {},
  last_lesson: null,
  per_track: [],
  positions: {},
};

let enrolled = false;
const roadmap = (): Roadmap => ({ phases: [], remaining_hours: 0, weeks_at_current_pace: 0, next_lesson: null, electives: [elective({ enrolled })] });

function serve(path: string) {
  if (path === "/curriculum/tracks/rust") return Promise.resolve(TRACK);
  if (path === "/roadmap") return Promise.resolve(roadmap());
  if (path === "/progress") return Promise.resolve(PROGRESS);
  if (path === "/curriculum") {
    const { intro: _intro, ...overview } = TRACK;
    const curriculum: Curriculum = {
      version: "1",
      tracks: [{ ...overview, modules: [{ slug: "rust/errors", title: "Errors", description: "", lesson_count: 1, estimated_hours: 0.5, prerequisites: [] }] }],
      patterns: [],
      lesson_count: 1,
      problem_count: 0,
    };
    return Promise.resolve(curriculum);
  }
  return Promise.reject(new Error(`unexpected GET ${path}`));
}

function renderAt(path: string) {
  const qc = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  return render(
    <QueryClientProvider client={qc}>
      <MemoryRouter initialEntries={[path]}>
        <Routes>
          <Route path="/learn" element={<Learn />} />
          <Route path="/learn/:track" element={<TrackPage />} />
        </Routes>
      </MemoryRouter>
    </QueryClientProvider>,
  );
}

beforeEach(() => {
  enrolled = false;
  mocks.user.current = null;
  mocks.get.mockReset().mockImplementation(serve);
  mocks.put.mockReset();
});
afterEach(cleanup);

describe("plural", () => {
  it("uses the singular for exactly one", () => {
    expect(plural(1, "lesson")).toBe("1 lesson");
    expect(plural(0, "lesson")).toBe("0 lessons");
    expect(plural(2, "lesson")).toBe("2 lessons");
    expect(plural(1, "child", "children")).toBe("1 child");
    expect(plural(3, "child", "children")).toBe("3 children");
    expect(trackSummary(1, 0, 0)).toBe("1 module · 0 lessons · 0 min");
  });
});

describe("track page and curriculum counts", () => {
  it("reads in the singular on the track page", async () => {
    renderAt("/learn/rust");
    expect(await screen.findByText("1 module · 1 lesson · 30 min")).toBeTruthy();
    expect(screen.getByText("1 lesson · 30 min")).toBeTruthy();
  });

  it("reads in the singular on the curriculum's track cards", async () => {
    renderAt("/learn");
    const card = await screen.findByTestId("track-card");
    expect(card.textContent).toContain("1 module · 1 lesson · 30 min");
  });
});

describe("enrolling from the track page", () => {
  it("asks signed-out visitors to sign in, as the roadmap does", async () => {
    renderAt("/learn/rust");
    const note = await screen.findByTestId("elective-note");
    expect(note.textContent).toBe("An elective, outside the core path. Sign in to enrol in it and follow it alongside.");
    expect(within(note).getByRole("link", { name: "Sign in" }).getAttribute("href")).toBe("/login");
    expect(screen.queryByRole("button", { name: /Enrol|Leave/ })).toBeNull();
    expect(mocks.get).not.toHaveBeenCalledWith("/roadmap");
  });

  it("enrols, stays busy until the roadmap says so, then offers to leave", async () => {
    mocks.user.current = { id: "u1" };
    let finish!: () => void;
    mocks.put.mockImplementation(() => new Promise<void>((r) => (finish = () => {
      enrolled = true;
      r();
    })));
    renderAt("/learn/rust");
    const enrol = await screen.findByRole("button", { name: "Enrol" });
    await waitFor(() => expect((enrol as HTMLButtonElement).disabled).toBe(false));
    expect(screen.queryByText("Enrolled")).toBeNull();

    fireEvent.click(enrol);
    await waitFor(() => expect(mocks.put).toHaveBeenCalledWith("/electives/rust", { enrolled: true }));
    await waitFor(() => expect((screen.getByTestId("elective-enrol") as HTMLButtonElement).disabled).toBe(true));
    await act(async () => finish());

    const leave = await screen.findByRole("button", { name: "Leave" });
    expect((leave as HTMLButtonElement).disabled).toBe(false);
    const note = screen.getByTestId("elective-note");
    expect(within(note).getByText("Enrolled")).toBeTruthy();
    expect(within(note).getByRole("link", { name: "roadmap" }).getAttribute("href")).toBe("/roadmap");

    mocks.put.mockImplementation(() => {
      enrolled = false;
      return Promise.resolve();
    });
    fireEvent.click(leave);
    await waitFor(() => expect(mocks.put).toHaveBeenLastCalledWith("/electives/rust", { enrolled: false }));
    expect(await screen.findByRole("button", { name: "Enrol" })).toBeTruthy();
    expect(screen.queryByText("Enrolled")).toBeNull();
  });

  it("shows why enrolling failed and lets the learner try again", async () => {
    mocks.user.current = { id: "u1" };
    mocks.put.mockRejectedValue(new ApiError(404, "not_found", "No such elective"));
    renderAt("/learn/rust");
    const enrol = await screen.findByRole("button", { name: "Enrol" });
    await waitFor(() => expect((enrol as HTMLButtonElement).disabled).toBe(false));
    fireEvent.click(enrol);
    expect((await screen.findByRole("alert")).textContent).toBe("No such elective");
    expect((screen.getByRole("button", { name: "Enrol" }) as HTMLButtonElement).disabled).toBe(false);
  });
});

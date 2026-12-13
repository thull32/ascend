// The review renders quiz text as Quiz.tsx does: language lessons' questions
// carry inline code and fenced blocks.
import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { MemoryRouter } from "react-router";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import type { ReviewAnswer, ReviewSession } from "../lib/types";

const mocks = vi.hoisted(() => ({ post: vi.fn(), session: null as unknown }));
vi.mock("../lib/api", async (orig) => {
  const actual = await orig<typeof import("../lib/api")>();
  return { ...actual, api: { ...actual.api, post: mocks.post } };
});
vi.mock("../lib/useStudyBeat", () => ({ useStudyBeat: () => {} }));
vi.mock("../lib/queries", () => ({
  useDailyReview: () => ({ data: mocks.session, error: null }),
  useDaily: () => ({ data: { day: "2026-12-13" } }),
}));

import Review from "./Review";

const SESSION: ReviewSession = {
  done: 0,
  target: 8,
  questions: [
    {
      id: "rust/errors/question-mark#1",
      lesson: "rust/errors/question-mark",
      lesson_title: "The ? operator",
      q: "What does `?` do here?\n\n```rust\nfn read() -> Result<String, io::Error> {\n    let s = fs::read_to_string(\"a\")?;\n    Ok(s)\n}\n```",
      options: ["Panics on `Err`", "Returns the `Err` early, converted with `From`", "Ignores the error"],
      new: true,
    },
  ],
};

function renderReview() {
  return render(
    <QueryClientProvider client={new QueryClient()}>
      <MemoryRouter>
        <Review />
      </MemoryRouter>
    </QueryClientProvider>,
  );
}

beforeEach(() => {
  mocks.post.mockReset();
  mocks.session = SESSION;
});
afterEach(cleanup);

it("renders a question's fenced block as highlighted code, and code in options and the explanation", async () => {
  renderReview();
  const question = screen.getByTestId("review-question");
  const code = question.querySelector("pre > code")!;
  expect(code.className).toContain("language-rust");
  expect(code.querySelector(".hljs-keyword")?.textContent).toBe("fn");
  expect(code.textContent).toBe('fn read() -> Result<String, io::Error> {\n    let s = fs::read_to_string("a")?;\n    Ok(s)\n}\n');
  expect(question.querySelector("p > code")?.textContent).toBe("?");
  // The question still names the group of options.
  expect(screen.getByRole("group").getAttribute("aria-labelledby")).toBe(question.id);

  const labels = screen.getAllByRole("radio").map((r) => r.closest("label")!);
  expect(labels[1]!.textContent).toBe("Returns the Err early, converted with From");
  expect(labels[1]!.querySelectorAll("code")).toHaveLength(2);
  for (const label of labels) expect(label.querySelector("p, pre, div, ul, blockquote")).toBeNull();

  const answer: ReviewAnswer = {
    correct: true,
    answer: 1,
    explanation: "`?` returns early:\n\n```rust\nlet s = match r { Ok(s) => s, Err(e) => return Err(e.into()) };\n```",
    due: "2026-12-15",
  };
  mocks.post.mockResolvedValue(answer);
  fireEvent.click(screen.getAllByRole("radio")[1]!);
  await act(async () => fireEvent.click(screen.getByRole("button", { name: "Check" })));
  const fences = document.querySelectorAll("pre > code.language-rust");
  expect(fences).toHaveLength(2);
  expect(fences[1]!.textContent).toBe("let s = match r { Ok(s) => s, Err(e) => return Err(e.into()) };\n");
});

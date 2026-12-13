// Quiz text renders code (inline spans, highlighted fences) without changing
// how existing plain-prose questions look.
import { act, cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { MemoryRouter } from "react-router";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import type { GradeResult, QuizPublicQuestion } from "../lib/types";

const mocks = vi.hoisted(() => ({ post: vi.fn() }));
vi.mock("../lib/api", async (orig) => {
  const actual = await orig<typeof import("../lib/api")>();
  return { ...actual, api: { ...actual.api, post: mocks.post } };
});
vi.mock("../lib/auth", () => ({ useAuth: () => ({ user: { id: "u1" } }) }));
vi.mock("../lib/queries", () => ({ useInvalidateProgress: () => () => {}, useCoachStatus: () => ({ data: { enabled: false } }) }));

import QuizBlock from "./Quiz";

const CODE_Q: QuizPublicQuestion = {
  q: "Does this compile?\n\n```rust\nfn main() {\n    let s = String::from(\"hi\");\n    let t = s;\n    println!(\"{s}\");\n}\n```",
  options: ["Yes, `s` is copied into `t`", "No: `s` was moved into `t`", "Yes, but it prints an empty string", "No: `println!` cannot take `{s}`"],
};
// Taken from existing quizzes: dunders, `**`, `$1`, `~`, `<`, globs and `snake_case` were plain text and must stay so.
const PROSE_Q: QuizPublicQuestion = {
  q: "bisect_left runs on objects whose class defines only __lt__; sum([0.1] * 10**6) and WHERE id = ANY($1) took ~1.35 ms vs ~4 ms with snake_case keys, O(n) work and Vec<T>.",
  options: ["Bucket words by wildcard pattern (h*t, *ot, ho*)", "> 5 ms, since $2 and $3 are rebound", "- 1 per probe, as in a[mid] < x", "Matches \\.clone\\(\\) in src"],
};

function renderQuiz(questions: QuizPublicQuestion[]) {
  return render(
    <MemoryRouter>
      <QuizBlock source={JSON.stringify(questions)} lessonSlug="lesson" />
    </MemoryRouter>,
  );
}

beforeEach(() => mocks.post.mockReset());
afterEach(cleanup);

it("renders a fenced code block with highlighting and code spans in options", async () => {
  renderQuiz([CODE_Q]);
  const question = screen.getByTestId("quiz-question");
  const code = question.querySelector("pre > code")!;
  expect(code.className).toContain("language-rust");
  expect(code.querySelector(".hljs-keyword")?.textContent).toBe("fn");
  expect(code.textContent).toBe('fn main() {\n    let s = String::from("hi");\n    let t = s;\n    println!("{s}");\n}\n');

  const labels = screen.getAllByRole("radio").map((r) => r.closest("label")!);
  expect(labels[1]!.querySelectorAll("code")).toHaveLength(2);
  expect(labels[1]!.textContent).toBe("No: s was moved into t");
  for (const label of labels) expect(label.querySelector("p, pre, div, ul, blockquote")).toBeNull();

  // The explanation from the server renders code too.
  const graded: GradeResult = {
    score: 1,
    total: 1,
    passed: true,
    questions: [{ correct: true, chosen: 1, answer: 1, explanation: "`let t = s;` moves the `String`:\n\n```rust\nlet t = s.clone();\n```\n\nwould keep both." }],
  };
  mocks.post.mockResolvedValue(graded);
  fireEvent.click(screen.getAllByRole("radio")[1]!);
  await act(async () => fireEvent.click(screen.getByRole("button", { name: "Check answers" })));
  const item = screen.getByTestId("quiz").querySelector("li")!;
  const fences = item.querySelectorAll("pre > code.language-rust");
  expect(fences).toHaveLength(2);
  expect(fences[1]!.textContent).toBe("let t = s.clone();\n");
  expect(within(item).getByText("String", { selector: "code" })).toBeTruthy();
});

it("renders an existing plain-prose question exactly as written", () => {
  renderQuiz([PROSE_Q]);
  const quiz = screen.getByTestId("quiz");
  expect(screen.getByTestId("quiz-question").textContent).toBe(`1.${PROSE_Q.q}`);
  const labels = screen.getAllByRole("radio").map((r) => r.closest("label")!);
  expect(labels.map((l) => l.textContent)).toEqual(PROSE_Q.options);
  // No emphasis, maths, strike-through, HTML, lists or quotes were made up.
  expect(quiz.querySelector("li em, li strong, li del, li .katex, li ul, li ol, li blockquote, li h1, li h2, li pre, li code")).toBeNull();
});

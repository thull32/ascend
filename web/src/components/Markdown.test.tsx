// Lesson prose highlights Rust and Go fences (rehype-highlight's common set).
import { cleanup, render } from "@testing-library/react";
import { MemoryRouter } from "react-router";
import { afterEach, expect, it } from "vitest";
import { Markdown } from "./Markdown";

afterEach(cleanup);

it.each([
  ["rust", "fn main() {\n    let x: u32 = 1;\n}"],
  ["go", "func main() {\n\tvar x int = 1\n}"],
])("highlights %s fences in lesson prose", (lang, code) => {
  const { container } = render(
    <MemoryRouter>
      <Markdown source={`Text.\n\n\`\`\`${lang}\n${code}\n\`\`\`\n`} />
    </MemoryRouter>,
  );
  const block = container.querySelector(`pre > code.language-${lang}`)!;
  expect(block.classList.contains("hljs")).toBe(true);
  expect(block.querySelector(".hljs-keyword")?.textContent).toBe(lang === "rust" ? "fn" : "func");
});

import { describe, expect, it } from "vitest";
import { passedIndex, readingLine, sectionIds } from "./reading";

const tops = (...ts: number[]) => ts.map((top, i) => ({ id: `h${i}`, top }));

describe("passedIndex", () => {
  it("is the last heading at or above the line", () => {
    expect(passedIndex(tops(500, 1400, 2600), 300, 900, false)).toBe(-1);
    expect(passedIndex(tops(300, 1200, 2400), 300, 900, false)).toBe(0);
    expect(passedIndex(tops(-900, 100, 1300), 300, 900, false)).toBe(1);
    expect(passedIndex(tops(-3000, -2000, -50), 300, 900, false)).toBe(2);
  });

  it("counts every heading in view once the page cannot scroll further", () => {
    expect(passedIndex(tops(-900, 100, 700, 1200), 300, 900, true)).toBe(2);
    expect(passedIndex(tops(-900, 100, 700, 1200), 300, 900, false)).toBe(1);
  });

  it("handles a lesson without sections", () => {
    expect(passedIndex([], 300, 900, true)).toBe(-1);
  });
});

describe("readingLine", () => {
  it("sits a third of the way down, below the header", () => {
    expect(readingLine(900)).toBe(300);
    expect(readingLine(200)).toBe(96);
  });
});

describe("sectionIds", () => {
  it("keeps only level-2 headings", () => {
    expect(sectionIds([{ level: 2, id: "a" }, { level: 3, id: "a-1" }, { level: 2, id: "b" }])).toEqual(["a", "b"]);
  });
});

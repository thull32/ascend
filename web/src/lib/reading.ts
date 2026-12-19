// Reading position on a lesson page: which section heading the reader has
// scrolled past. The server stores the furthest one (PUT
// /progress/lessons/<slug>/position) and only moves it forward.

/** A section heading's top edge, relative to the viewport, in document order. */
export interface HeadingTop {
  id: string;
  top: number;
}

/**
 * The index of the furthest heading the reader has passed, or -1 for none.
 * A heading is passed once its top is at or above `line` (a height from the
 * top of the viewport). At the bottom of the page the headings still below
 * the line cannot scroll up to it, so every heading in view counts as passed.
 */
export function passedIndex(headings: HeadingTop[], line: number, viewportHeight: number, atBottom: boolean): number {
  let passed = -1;
  headings.forEach((h, i) => {
    if (h.top <= line || (atBottom && h.top < viewportHeight)) passed = i;
  });
  return passed;
}

/** Where the reading line sits: a third of the way down the viewport, and
 *  never above the sticky header (headings scroll to 5rem below the top). */
export function readingLine(viewportHeight: number): number {
  return Math.max(96, viewportHeight / 3);
}

/** The ids of a lesson's sections: its level-2 headings. */
export function sectionIds(toc: { level: number; id: string }[]): string[] {
  return toc.filter((h) => h.level === 2).map((h) => h.id);
}

// The lesson page's reading position: watches the section headings scroll
// past and reports the furthest one beyond the saved position, debounced, so
// a quick scroll sends one request. The server keeps only forward moves.
import { useEffect, useRef, useState } from "react";
import { useSavePosition } from "./queries";
import { passedIndex, readingLine } from "./reading";

const DEBOUNCE_MS = 1000;

/**
 * Returns the index (in `ids`) of the furthest section reached: the saved one
 * or a further one passed on this visit; -1 for none. Reports nothing unless
 * `enabled` (a signed-in reader whose progress has loaded).
 */
export function useReadingPosition(slug: string, ids: string[], saved: string | null, enabled: boolean): number {
  const save = useSavePosition();
  const mutate = useRef(save.mutate);
  const savedIndex = saved ? ids.indexOf(saved) : -1;
  const floor = useRef(savedIndex);
  useEffect(() => {
    mutate.current = save.mutate;
    floor.current = savedIndex;
  });
  const [passed, setPassed] = useState<{ slug: string; index: number }>({ slug, index: -1 });
  const key = ids.join("\n");

  useEffect(() => {
    if (!enabled || ids.length === 0) return;
    let best = -1;
    let frame = 0;
    let timer: ReturnType<typeof setTimeout> | undefined;
    let pending: string | null = null;
    const flush = () => {
      if (pending) mutate.current({ slug, heading: pending });
      pending = null;
    };
    const check = () => {
      frame = 0;
      const height = window.innerHeight;
      const tops = ids.map((id) => ({ id, top: document.getElementById(id)?.getBoundingClientRect().top ?? Infinity }));
      const atBottom = window.scrollY + height >= document.documentElement.scrollHeight - 2;
      const i = passedIndex(tops, readingLine(height), height, atBottom);
      if (i <= Math.max(best, floor.current)) return;
      best = i;
      setPassed({ slug, index: i });
      pending = ids[i] ?? null;
      clearTimeout(timer);
      timer = setTimeout(flush, DEBOUNCE_MS);
    };
    const onScroll = () => {
      if (!frame) frame = requestAnimationFrame(check);
    };
    window.addEventListener("scroll", onScroll, { passive: true });
    return () => {
      window.removeEventListener("scroll", onScroll);
      cancelAnimationFrame(frame);
      clearTimeout(timer);
      flush();
    };
    // `key` stands for `ids`.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [slug, key, enabled]);

  return Math.max(savedIndex, passed.slug === slug ? passed.index : -1);
}

/**
 * Scrolls to the heading named by the URL's hash once the lesson has
 * rendered. Blocks above it that load later (editors, diagrams) push it
 * down, so it is kept in place while the page settles, until the reader
 * scrolls themselves.
 */
export function useScrollToHash(hash: string, ready: boolean, slug: string) {
  useEffect(() => {
    if (!ready || !hash) return;
    const id = decodeURIComponent(hash.slice(1));
    const target = () => document.getElementById(id);
    const first = target();
    if (!first) return;
    first.scrollIntoView();
    if (typeof ResizeObserver === "undefined") return;
    let moved = false;
    const stop = () => {
      moved = true;
    };
    const observer = new ResizeObserver(() => {
      if (!moved) target()?.scrollIntoView();
    });
    observer.observe(first.closest("article") ?? document.body);
    window.addEventListener("wheel", stop, { passive: true });
    window.addEventListener("touchstart", stop, { passive: true });
    window.addEventListener("keydown", stop);
    const done = () => {
      observer.disconnect();
      window.removeEventListener("wheel", stop);
      window.removeEventListener("touchstart", stop);
      window.removeEventListener("keydown", stop);
    };
    const timer = setTimeout(done, 3000);
    return () => {
      clearTimeout(timer);
      done();
    };
  }, [hash, ready, slug]);
}

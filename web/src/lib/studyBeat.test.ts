import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { BEAT_EVERY_MS, startStudyBeats } from "./studyBeat";

describe("study beats", () => {
  beforeEach(() => {
    vi.useFakeTimers();
  });
  afterEach(() => {
    vi.useRealTimers();
  });

  function start(visible = () => true) {
    const send = vi.fn();
    const beats = startStudyBeats({ send, visible });
    return { send, beats };
  }

  it("beats once a minute while the learner keeps working", () => {
    const { send, beats } = start();
    vi.advanceTimersByTime(BEAT_EVERY_MS - 1);
    expect(send).not.toHaveBeenCalled();
    vi.advanceTimersByTime(1);
    expect(send).toHaveBeenCalledTimes(1);
    for (let i = 0; i < 4; i++) {
      vi.advanceTimersByTime(30_000);
      beats.interacted();
      vi.advanceTimersByTime(30_000);
    }
    expect(send).toHaveBeenCalledTimes(5);
    beats.stop();
  });

  it("stops after two idle minutes and resumes on the next interaction", () => {
    const { send, beats } = start();
    // Opening the page counts as an interaction: beats at 1 and 2 minutes.
    vi.advanceTimersByTime(5 * BEAT_EVERY_MS);
    expect(send).toHaveBeenCalledTimes(2);
    beats.interacted();
    vi.advanceTimersByTime(BEAT_EVERY_MS);
    expect(send).toHaveBeenCalledTimes(3);
    beats.stop();
  });

  it("does not beat while the tab is hidden", () => {
    let shown = false;
    const { send, beats } = start(() => shown);
    vi.advanceTimersByTime(BEAT_EVERY_MS);
    expect(send).not.toHaveBeenCalled();
    shown = true;
    beats.interacted();
    vi.advanceTimersByTime(BEAT_EVERY_MS);
    expect(send).toHaveBeenCalledTimes(1);
    beats.stop();
  });

  it("beats while audio plays, with no input and the tab hidden", () => {
    let playing = true;
    const send = vi.fn();
    const beats = startStudyBeats({ send, visible: () => false, active: () => playing });
    vi.advanceTimersByTime(10 * BEAT_EVERY_MS);
    expect(send).toHaveBeenCalledTimes(10);
    playing = false;
    vi.advanceTimersByTime(5 * BEAT_EVERY_MS);
    expect(send).toHaveBeenCalledTimes(10);
    beats.stop();
  });

  it("gives two idle minutes after the audio stops on a visible page", () => {
    let playing = true;
    const send = vi.fn();
    const beats = startStudyBeats({ send, visible: () => true, active: () => playing });
    vi.advanceTimersByTime(5 * BEAT_EVERY_MS);
    playing = false;
    vi.advanceTimersByTime(5 * BEAT_EVERY_MS);
    // Five while playing, then two more before the page counts as idle.
    expect(send).toHaveBeenCalledTimes(7);
    beats.stop();
  });

  it("keeps the usual rule when nothing is playing", () => {
    const send = vi.fn();
    const beats = startStudyBeats({ send, visible: () => false, active: () => false });
    vi.advanceTimersByTime(3 * BEAT_EVERY_MS);
    expect(send).not.toHaveBeenCalled();
    beats.stop();
  });

  it("stops for good when stopped", () => {
    const { send, beats } = start();
    beats.stop();
    beats.interacted();
    vi.advanceTimersByTime(10 * BEAT_EVERY_MS);
    expect(send).not.toHaveBeenCalled();
  });
});

// The timer behind the study heartbeat (useStudyBeat). Kept free of React
// and the DOM so it can be tested with fake timers.
//
// Once a minute, while the page is visible and the learner has done
// something in the last two minutes, it calls `send`. The server counts at
// most one minute per beat and ignores beats under 50 seconds apart, so a
// second timer on another page cannot inflate the count.

export const BEAT_EVERY_MS = 60_000;
export const IDLE_AFTER_MS = 2 * 60_000;

export interface StudyBeats {
  /** The learner did something (a key, a pointer, a scroll). */
  interacted: () => void;
  stop: () => void;
}

export function startStudyBeats({ send, visible, now = Date.now }: { send: () => void; visible: () => boolean; now?: () => number }): StudyBeats {
  // Opening the page counts as doing something.
  let last = now();
  const timer = setInterval(() => {
    if (visible() && now() - last <= IDLE_AFTER_MS) send();
  }, BEAT_EVERY_MS);
  return {
    interacted: () => {
      last = now();
    },
    stop: () => clearInterval(timer),
  };
}

// The timer behind the study heartbeat (useStudyBeat). Kept free of React
// and the DOM so it can be tested with fake timers.
//
// Once a minute, while the page is visible and the learner has done
// something in the last two minutes, it calls `send`. A page can also say
// the learner is studying with no input at all (`active`: audio playing on
// the Listen page): then it beats even with the tab hidden, since people
// listen with the tab in the background. The server counts at most one
// minute per beat and ignores beats under 50 seconds apart, so a second
// timer on another page cannot inflate the count.

export const BEAT_EVERY_MS = 60_000;
export const IDLE_AFTER_MS = 2 * 60_000;

export interface StudyBeats {
  /** The learner did something (a key, a pointer, a scroll). */
  interacted: () => void;
  stop: () => void;
}

export function startStudyBeats({
  send,
  visible,
  active = () => false,
  now = Date.now,
}: {
  send: () => void;
  visible: () => boolean;
  /** Studying regardless of input and visibility, e.g. listening. */
  active?: () => boolean;
  now?: () => number;
}): StudyBeats {
  // Opening the page counts as doing something.
  let last = now();
  const timer = setInterval(() => {
    if (active()) {
      // Listening counts as doing something: pausing starts the idle clock.
      last = now();
      send();
    } else if (visible() && now() - last <= IDLE_AFTER_MS) {
      send();
    }
  }, BEAT_EVERY_MS);
  return {
    interacted: () => {
      last = now();
    },
    stop: () => clearInterval(timer),
  };
}

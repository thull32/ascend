// Counts minutes of active study toward the daily goal. Mounted on the pages
// where studying happens (lessons, problems, the review, mock interviews,
// the coach and listening).
import { useQueryClient } from "@tanstack/react-query";
import { useEffect, useRef } from "react";
import { api } from "./api";
import { useAuth } from "./auth";
import { startStudyBeats } from "./studyBeat";
import type { Daily, DailyBeat } from "./types";

const ACTIVITY = ["keydown", "pointerdown", "pointermove", "scroll", "touchstart"] as const;

/** `active`: the learner is studying with no input, even with the tab
 *  hidden (audio playing). Read once a minute. */
export function useStudyBeat({ active }: { active?: () => boolean } = {}) {
  const { user } = useAuth();
  const qc = useQueryClient();
  const userId = user?.id;
  const activeRef = useRef(active);
  activeRef.current = active;
  useEffect(() => {
    if (!userId) return;
    const key = ["daily", userId];
    let lastMet: boolean | undefined;
    const beats = startStudyBeats({
      visible: () => document.visibilityState === "visible",
      active: () => activeRef.current?.() ?? false,
      send: () => {
        api
          .post<DailyBeat>("/daily/beat")
          .then((b) => {
            const before = qc.getQueryData<Daily>(key)?.goal_met ?? lastMet;
            lastMet = b.goal_met;
            qc.setQueryData<Daily>(key, (d) => (d ? { ...d, minutes: b.minutes, goal_minutes: b.goal_minutes, goal_met: b.goal_met } : d));
            // Meeting the goal can earn a badge: fetch the overview again.
            if (b.goal_met && before === false) void qc.invalidateQueries({ queryKey: ["daily"] });
          })
          .catch(() => {
            /* a missed beat is a missed minute, nothing more */
          });
      },
    });
    const onActivity = () => beats.interacted();
    // Capture, so scrolls inside panes (which do not bubble) count too.
    for (const e of ACTIVITY) window.addEventListener(e, onActivity, { capture: true, passive: true });
    return () => {
      beats.stop();
      for (const e of ACTIVITY) window.removeEventListener(e, onActivity, { capture: true });
    };
  }, [userId, qc]);
}

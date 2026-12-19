// TanStack Query hooks. Content queries are cached for a long time (the
// server sets ETags and content only changes on deploy); user state queries
// are short-lived.
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { api } from "./api";
import { useAuth } from "./auth";
import type { CoachStatus, Curriculum, Daily, Lesson, Module, Problem, ProblemSummary, ProgressSummary, ReadingPosition, ReviewSession, Roadmap, SearchHit, Track } from "./types";

const CONTENT_STALE = 30 * 60 * 1000;

/** Optional features this deployment has (an AI key, an email provider, a compiler for Rust and Go exercises). */
export const useFeatures = () =>
  useQuery({
    queryKey: ["features"],
    queryFn: () => api.get<{ ai: boolean; email: boolean; contact: string | null; signups: "open" | "invite"; audio: boolean; compiled_exercises: boolean; push: boolean }>("/features"),
    staleTime: 10 * 60_000,
  });
export const useCurriculum = () => useQuery({ queryKey: ["curriculum"], queryFn: () => api.get<Curriculum>("/curriculum"), staleTime: CONTENT_STALE });
export const useTrack = (slug: string) => useQuery({ queryKey: ["track", slug], queryFn: () => api.get<Track>(`/curriculum/tracks/${slug}`), staleTime: CONTENT_STALE });
export const useModule = (track: string, module: string) =>
  useQuery({ queryKey: ["module", track, module], queryFn: () => api.get<Module>(`/curriculum/modules/${track}/${module}`), staleTime: CONTENT_STALE });
export const useLesson = (slug: string) => useQuery({ queryKey: ["lesson", slug], queryFn: () => api.get<Lesson>(`/lessons/${slug}`), staleTime: CONTENT_STALE });
export const useProblems = (params: { pattern?: string; list?: string; difficulty?: string } = {}) => {
  const qs = new URLSearchParams(Object.entries(params).filter(([, v]) => v) as [string, string][]).toString();
  return useQuery({ queryKey: ["problems", qs], queryFn: () => api.get<ProblemSummary[]>(`/problems${qs ? `?${qs}` : ""}`), staleTime: CONTENT_STALE });
};
export const useProblem = (slug: string) => useQuery({ queryKey: ["problem", slug], queryFn: () => api.get<Problem>(`/problems/${slug}`), staleTime: CONTENT_STALE });
export const useSearch = (q: string) =>
  useQuery({ queryKey: ["search", q], queryFn: () => api.get<SearchHit[]>(`/search?q=${encodeURIComponent(q)}`), enabled: q.trim().length > 1, staleTime: 60_000 });

export function useProgress() {
  const { user } = useAuth();
  return useQuery({ queryKey: ["progress", user?.id], queryFn: () => api.get<ProgressSummary>("/progress"), enabled: !!user, staleTime: 15_000 });
}
export function useRoadmap() {
  const { user } = useAuth();
  return useQuery({ queryKey: ["roadmap", user?.id], queryFn: () => api.get<Roadmap>("/roadmap"), staleTime: 15_000 });
}
export function useCoachStatus() {
  const { user } = useAuth();
  return useQuery({ queryKey: ["coach-status", user?.id], queryFn: () => api.get<CoachStatus>("/coach/status"), enabled: !!user, staleTime: 60_000 });
}

/** Today's plan, streak, calendar and badges. The server marks a badge
 *  `new` only in the response that awarded it, which may be read on another
 *  page; the mark is carried over to later reads until the learner
 *  dismisses it (useDismissNewBadges). */
export function useDaily() {
  const { user } = useAuth();
  const qc = useQueryClient();
  const key = ["daily", user?.id];
  return useQuery({
    queryKey: key,
    queryFn: async () => {
      const unseen = new Set(qc.getQueryData<Daily>(key)?.badges.filter((b) => b.new).map((b) => b.id));
      const d = await api.get<Daily>("/daily");
      return unseen.size ? { ...d, badges: d.badges.map((b) => (unseen.has(b.id) ? { ...b, new: true } : b)) } : d;
    },
    enabled: !!user,
    staleTime: 15_000,
  });
}
export function useDismissNewBadges() {
  const { user } = useAuth();
  const qc = useQueryClient();
  return () => qc.setQueryData<Daily>(["daily", user?.id], (d) => d && { ...d, badges: d.badges.map((b) => ({ ...b, new: false })) });
}
/** What is left of today's review. Read once per visit: an answered
 *  question leaves the server's list, so the page steps through its copy. */
export function useDailyReview() {
  const { user } = useAuth();
  return useQuery({
    queryKey: ["daily-review", user?.id],
    queryFn: () => api.get<ReviewSession>("/daily/review"),
    enabled: !!user,
    staleTime: Infinity,
    gcTime: 0,
    refetchOnWindowFocus: false,
    refetchOnReconnect: false,
  });
}

/** Lessons, quizzes and submissions change progress, the roadmap and
 *  today's plan. */
export function useInvalidateProgress() {
  const qc = useQueryClient();
  return () => {
    void qc.invalidateQueries({ queryKey: ["progress"] });
    void qc.invalidateQueries({ queryKey: ["roadmap"] });
    void qc.invalidateQueries({ queryKey: ["daily"] });
  };
}

export function useSetLessonStatus() {
  const invalidate = useInvalidateProgress();
  return useMutation({
    mutationFn: ({ slug, status }: { slug: string; status: "in_progress" | "completed" }) => api.put(`/progress/lessons/${slug}`, { status }),
    onSuccess: invalidate,
  });
}

/** Reports the furthest section heading the reader has passed in a lesson. */
export function useSavePosition() {
  const qc = useQueryClient();
  return useMutation({
    mutationFn: ({ slug, heading }: { slug: string; heading: string }) => api.put<ReadingPosition>(`/progress/lessons/${slug}/position`, { heading }),
    onSuccess: () => {
      void qc.invalidateQueries({ queryKey: ["progress"] });
      void qc.invalidateQueries({ queryKey: ["daily"] });
    },
  });
}

export function useSetElective() {
  const qc = useQueryClient();
  return useMutation({
    mutationFn: ({ track, enrolled }: { track: string; enrolled: boolean }) => api.put(`/electives/${track}`, { enrolled }),
    // Stay pending until the roadmap has refetched, so the control never
    // shows its old label as if the click had not taken.
    onSuccess: () => Promise.all([qc.invalidateQueries({ queryKey: ["progress"] }), qc.invalidateQueries({ queryKey: ["roadmap"] })]),
  });
}

export function useSetModulePreference() {
  const invalidate = useInvalidateProgress();
  return useMutation({
    mutationFn: ({ slug, preference }: { slug: string; preference: "normal" | "confident" | "priority" }) => api.put(`/progress/modules/${slug}`, { preference }),
    onSuccess: invalidate,
  });
}

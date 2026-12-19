// Mirrors the JSON shapes produced by crates/api. Keep in sync with the Rust
// `Serialize` structs; the API is the source of truth.

export type Difficulty = "intro" | "easy" | "medium" | "hard" | "expert";

export interface User {
  id: string;
  email: string;
  display_name: string;
  role: string;
  target_company: string | null;
  target_level: string | null;
  weekly_hours: number;
  preferred_language: "python" | "javascript" | "typescript";
  /** IANA time zone; streak days are counted in it. null means UTC. */
  timezone: string | null;
  /** The daily goal, in minutes of active study (5 to 240). */
  daily_minutes: number;
  /** Local hour (0 to 23) for the reminder email; null means no reminder. */
  reminder_hour: number | null;
  /** The learner followed a verification or password-reset link. */
  email_verified: boolean;
  onboarded: boolean;
  created_at: string;
}

export interface ModuleOverview {
  slug: string;
  title: string;
  description: string;
  lesson_count: number;
  estimated_hours: number;
  prerequisites: string[];
}

export interface TrackOverview {
  slug: string;
  title: string;
  description: string;
  icon: string;
  /** null for an elective track, which sits outside the phases. */
  phase: number | null;
  /** Electives (language tracks, say) stay off the roadmap until the learner enrols. */
  elective: boolean;
  lesson_count: number;
  estimated_hours: number;
  modules: ModuleOverview[];
}

export interface Pattern {
  slug: string;
  title: string;
  lesson: string | null;
  problem_count: number;
}

export interface Curriculum {
  version: string;
  tracks: TrackOverview[];
  patterns: Pattern[];
  lesson_count: number;
  problem_count: number;
}

export interface LessonSummary {
  slug: string;
  title: string;
  description: string;
  minutes: number;
  difficulty: Difficulty;
  tags: string[];
  has_exercise: boolean;
  has_quiz: boolean;
  has_viz: boolean;
  order: number;
}

export interface Module {
  slug: string;
  track_slug: string;
  track_title?: string;
  title: string;
  description: string;
  order: number;
  prerequisites: string[];
  intro: string;
  lessons: LessonSummary[];
  estimated_hours: number;
}

export interface Track extends Omit<TrackOverview, "modules"> {
  intro: string;
  modules: Module[];
}

export interface TestCase {
  args: unknown[];
  expected: unknown;
  hidden?: boolean;
  any_order?: boolean;
  label?: string | null;
}

export interface ExerciseSpec {
  id: string;
  title: string;
  prompt: string;
  languages: string[];
  entry: string;
  starter: Record<string, string>;
  tests: TestCase[];
  hints: string[];
  time_limit_ms: number;
  /** Program exercises (rust/go): the test file per language, read-only for the learner. */
  test_file?: Record<string, string>;
  /** Program exercises: the test functions the server runs, per language. */
  test_names?: Record<string, string[]>;
  /** Program exercises: lints beyond the defaults (`clippy::unwrap_used`). */
  lints?: string[];
  /** Program exercises: patterns the learner's file must not contain. */
  forbid?: ForbidRule[];
}

export interface ForbidRule {
  pattern: string;
  message: string;
}

export interface Heading {
  level: number;
  text: string;
  id: string;
}

export interface LessonRef {
  slug: string;
  title: string;
}

export interface Lesson {
  summary: LessonSummary;
  track_slug: string;
  track_title: string;
  module_slug: string;
  module_title: string;
  body: string;
  toc: Heading[];
  exercises: ExerciseSpec[];
  quiz_question_count: number;
  problems: ProblemSummary[];
  prev: LessonRef | null;
  next: LessonRef | null;
  siblings: LessonSummary[];
}

export interface Signature {
  name: string;
  starter: string;
}

export interface ProblemSummary {
  slug: string;
  title: string;
  difficulty: Difficulty;
  patterns: string[];
  lists: string[];
  order: number;
  lesson: string | null;
}

export interface Problem extends ProblemSummary {
  companies: string[];
  statement: string;
  hints: string[];
  signatures: Record<string, Signature>;
  tests: TestCase[];
  time_limit_ms: number;
  visible_tests: number;
}

export interface SearchHit {
  kind: "lesson" | "problem";
  slug: string;
  title: string;
  description: string;
  score: number;
}

export type ModulePreference = "normal" | "confident" | "priority";

export interface ProgressSummary {
  lessons_completed: number;
  lessons_total: number;
  lessons_in_progress: number;
  problems_solved: number;
  problems_total: number;
  quizzes_passed: number;
  streak_days: number;
  xp: number;
  completed_slugs: string[];
  in_progress_slugs: string[];
  solved_problem_slugs: string[];
  module_preferences: Record<string, ModulePreference>;
  last_lesson: string | null;
  per_track: { track_slug: string; completed: number; total: number }[];
  /** Lesson slug to the id of the furthest section heading reached in it. */
  positions: Record<string, string>;
}

/** PUT /progress/lessons/<slug>/position. */
export interface ReadingPosition {
  heading: string | null;
  sections_reached: number;
  sections_total: number;
  /** The report moved the position forward. */
  advanced: boolean;
  /** The advance counted as a section read today. */
  counted: boolean;
}

export interface RoadmapModule {
  slug: string;
  title: string;
  track_slug: string;
  track_title: string;
  description: string;
  estimated_hours: number;
  lesson_count: number;
  completed: number;
  preference: ModulePreference;
  locked_by: string[];
  first_incomplete_lesson: string | null;
}

export interface Roadmap {
  phases: { phase: number; title: string; modules: RoadmapModule[] }[];
  remaining_hours: number;
  weeks_at_current_pace: number;
  next_lesson: RoadmapNext | null;
  electives: RoadmapElective[];
}

export interface RoadmapNext {
  slug: string;
  title: string;
  module_title: string;
}

export interface RoadmapElective {
  track_slug: string;
  track_title: string;
  description: string;
  icon: string;
  enrolled: boolean;
  estimated_hours: number;
  lesson_count: number;
  completed: number;
  modules: RoadmapModule[];
  /** Only once enrolled. */
  next_lesson: RoadmapNext | null;
}

export interface QuizPublicQuestion {
  q: string;
  options: string[];
}

export interface GradeResult {
  score: number;
  total: number;
  passed: boolean;
  questions: { correct: boolean; chosen: number; answer: number; explanation: string }[];
}

export interface GeneratedQuiz {
  questions: { q: string; options: string[]; answer: number; explanation: string }[];
}

export interface Submission {
  id: string;
  target_kind: string;
  target_slug: string;
  language: string;
  code: string;
  passed: boolean;
  passed_count: number;
  total_count: number;
  runtime_ms: number | null;
  results: unknown;
  created_at: string;
}

/** POST /api/submissions: the server ran the code; this is its verdict. */
export interface GradedSubmission extends Submission {
  compile_error: string | null;
  tests: GradedTest[];
  /** Compiler and linter findings (rust/go); absent or [] for python/javascript. */
  diagnostics?: Diagnostic[];
  /** Checks beyond the tests (rust/go); absent or [] for python/javascript. */
  checks?: SubmissionCheck[];
  /** A passing problem: when it is due to be solved again. */
  schedule?: PracticeSchedule;
}

export interface GradedTest {
  index: number;
  passed: boolean;
  error: string | null;
  ms: number | null;
  /** rust/go: the test function's name. */
  name?: string | null;
  /** rust/go: what the test printed (the panic message, `t.Errorf` lines). */
  output?: string | null;
}

export interface Diagnostic {
  severity: "error" | "warning";
  file: "source" | "tests";
  /** 1-based; 0 when the tool gave no position. */
  line: number;
  column: number;
  end_line: number;
  end_column: number;
  code: string | null;
  /** One line. */
  message: string;
  /** The compiler's own multi-line rendering, shown verbatim. */
  rendered: string;
}

export interface SubmissionCheck {
  id: "lint" | "forbid";
  passed: boolean;
  message: string;
}

export interface CommentView {
  id: string;
  parent_id: string | null;
  body: string;
  author_name: string;
  /** Null when the author has deleted their account. */
  author_id: string | null;
  deleted: boolean;
  created_at: string;
  replies: CommentView[];
}

export interface CoachStatus {
  enabled: boolean;
  model: string;
  budget: {
    requests_used: number;
    requests_limit: number;
    input_tokens_used: number;
    input_tokens_limit: number;
    output_tokens_used: number;
    output_tokens_limit: number;
    cache_read_tokens: number;
  } | null;
}

export interface Conversation {
  id: string;
  title: string;
  context: CoachContext;
  created_at: string;
  updated_at: string;
}

export interface CoachContext {
  kind?: "lesson" | "problem" | "roadmap" | "general";
  slug?: string;
  code?: string;
  language?: string;
}

export interface ChatMessage {
  id: string;
  conversation_id: string;
  role: "user" | "assistant";
  content: string;
  created_at: string;
}

export type InterviewKind = "coding" | "system_design" | "behavioral" | "networking";
export type AssistantMode = "solo" | "assisted";

export interface TranscriptEntry {
  role: "interviewer" | "candidate" | "assistant" | "candidate_to_assistant" | "system";
  content: string;
  at: string;
}

export interface Evaluation {
  overall_score: number;
  verdict: string;
  summary: string;
  strengths: string[];
  improvements: string[];
  dimensions: { name: string; score: number; notes: string }[];
  next_steps: string[];
}

export interface Interview {
  id: string;
  kind: InterviewKind;
  assistant_mode: AssistantMode;
  problem_slug: string | null;
  prompt: string;
  duration_minutes: number;
  status: "active" | "grading" | "completed" | "abandoned";
  transcript: TranscriptEntry[];
  final_code: string | null;
  language: string | null;
  evaluation: Evaluation | { summary: string } | null;
  score: number | null;
  started_at: string;
  ended_at: string | null;
  /** Last change; while grading, when grading began. */
  updated_at: string;
}

// The daily goal (crates/core/src/services/daily.rs). Dates are the
// learner's local days as "YYYY-MM-DD".

export interface Streak {
  /** Consecutive active days ending today, or yesterday while today is open. */
  days: number;
  longest: number;
  /** Missed days the streak forgave. */
  frozen: string[];
  /** Missing today would be forgiven. */
  freeze_available: boolean;
}

export interface ReviewPlan {
  /** Questions answered today. */
  done: number;
  /** Questions waiting in today's review. */
  remaining: number;
}

export interface CodePlan {
  kind: "problem" | "exercise";
  slug: string;
  title: string;
  difficulty: Difficulty | null;
  /** Where to open it in the app. */
  path: string;
  /** Submitted an attempt today. */
  attempted: boolean;
  passed: boolean;
}

/** A solved problem due to be solved again (one a day). */
export interface CodeAgainPlan {
  slug: string;
  title: string;
  difficulty: Difficulty;
  /** The problem page; starts from the starter code while still to do. */
  path: string;
  /** Days since the latest passing attempt, in the learner's own days. */
  days_since_solved: number | null;
  /** Solved problems due today, this one included until it is done. */
  due_count: number;
  /** Solved again today. */
  done: boolean;
  /** Once done: the day it is due again. */
  comes_back: string | null;
}

/** An exercise from an enrolled elective track. */
export interface ElectiveCodePlan {
  track_slug: string;
  track_title: string;
  /** `<lesson slug>#<exercise id>` */
  slug: string;
  title: string;
  lesson_slug: string;
  lesson_title: string;
  /** The lesson page, at the exercise. */
  path: string;
  /** Submitted an attempt today. */
  attempted: boolean;
  passed: boolean;
}

/** A lesson whose review questions the learner keeps missing. */
export interface WeakLesson {
  slug: string;
  title: string;
  misses: number;
  questions: number;
}

/** Where a solved problem stands after a passing submission. */
export interface PracticeSchedule {
  /** scheduled: first solve; advanced: solved again once due; unchanged: solved before it was due. */
  change: "scheduled" | "advanced" | "unchanged";
  box: number;
  /** The day it is due to be solved again. */
  due: string;
}

export interface LessonPlan {
  slug: string;
  title: string;
  module_title: string;
  minutes: number;
  /** The furthest section reached, where reading picks up; null before the first. */
  continue_at: { id: string; title: string } | null;
  sections_reached: number;
  sections_total: number;
  /** The rest of the lesson from where to continue, at least 1. */
  minutes_left: number;
  /** The section to read next, at least 1. */
  next_section_minutes: number;
  /** A new section read, or a lesson of the same path finished, today. */
  done: boolean;
}

/** The roadmap's remaining hours at the planned and the actual weekly pace. */
export interface Pace {
  planned_hours_per_week: number;
  /** Over the last `measured_days` days; null with no study minutes. */
  actual_hours_per_week: number | null;
  measured_days: number;
  remaining_hours: number;
  weeks_at_planned: number | null;
  weeks_at_actual: number | null;
}

export interface ElectiveLessonPlan extends LessonPlan {
  track_slug: string;
  track_title: string;
}

export interface CalendarDay {
  day: string;
  minutes: number;
  /** A completed step that day: it counts toward the streak. */
  active: boolean;
  goal_met: boolean;
  /** A missed day the streak forgave. */
  frozen: boolean;
}

export interface DailyBadge {
  id: string;
  title: string;
  description: string;
  /** Null until earned. */
  earned_at: string | null;
  /** Earned by the request that returned it: celebrate once. */
  new: boolean;
}

export interface Daily {
  /** Today where the learner is. */
  day: string;
  goal_minutes: number;
  minutes: number;
  goal_met: boolean;
  streak: Streak;
  review: ReviewPlan;
  code: CodePlan | null;
  /** A solved problem due to be solved again. */
  code_again: CodeAgainPlan | null;
  /** An exercise from each enrolled elective track that has one. */
  elective_code: ElectiveCodePlan[];
  /** Lessons whose review questions are missed most. */
  weak: WeakLesson[];
  /** The core roadmap's next lesson. */
  lesson: LessonPlan | null;
  /** The next lesson of each elective track the learner is enrolled in and has not finished. */
  electives: ElectiveLessonPlan[];
  /** Days with anything on them in the last 126, oldest first. */
  calendar: CalendarDay[];
  /** The whole catalogue, earned or not. */
  badges: DailyBadge[];
  pace: Pace;
}

export interface DailyBeat {
  minutes: number;
  goal_minutes: number;
  goal_met: boolean;
}

export interface ReviewQuestion {
  /** `<lesson key>#<n>` */
  id: string;
  lesson: string;
  lesson_title: string;
  q: string;
  options: string[];
  /** Not asked before. */
  new: boolean;
}

export interface ReviewSession {
  done: number;
  target: number;
  questions: ReviewQuestion[];
}

export interface ReviewAnswer {
  correct: boolean;
  answer: number;
  explanation: string;
  /** When the question comes back. */
  due: string;
}

export interface ApiErrorBody {
  code: string;
  message: string;
}

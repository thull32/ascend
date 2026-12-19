//! The daily goal: a few minutes of study every day, and a plan for them.
//!
//! * **Minutes.** The goal is minutes of active study (`users.daily_minutes`).
//!   The browser sends a beat a minute while a lesson, problem, review, mock
//!   interview or coach page is open and in use, or audio plays on the
//!   listening page; [`DailyService::beat`] counts at most one a minute
//!   into `study_days`.
//! * **The plan.** Reading alone does not make a day: [`Daily`] offers a
//!   short text review (the same Leitner schedule as the audio review, see
//!   [`super::review`]), one coding problem and the next lesson, plus the
//!   next lesson of each elective track the learner is enrolled in. A
//!   lesson step continues at the furthest section reached and estimates
//!   the minutes left ([`super::reading`]); it is done for the day once a
//!   new section counted as read, or a lesson was finished. From
//!   [`super::practice`]: a solved problem due to be solved again, an
//!   exercise from each enrolled elective, and the lessons whose questions
//!   are missed most.
//! * **Pace.** The roadmap's remaining hours at the weekly hours the
//!   learner planned and at the minutes they actually studied lately.
//! * **Streak.** Unchanged: a day with any completed step
//!   ([`super::activity`]), with one missed day a week forgiven. Time on a
//!   page counts toward the goal, not the streak.
//! * **Badges.** Milestones, awarded when the overview is read.
//! * **Reminder.** Opt-in, at the learner's chosen local hour, sent only
//!   while the day's goal is still open: by email and as a notification on
//!   each device where they turned notifications on ([`super::push`]).
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use chrono::{DateTime, Duration, NaiveDate, Utc};
use sea_orm::*;
use serde::Serialize;
use uuid::Uuid;

use super::activity::{self, LOCAL_TODAY, Streak};
use super::practice::{self, CodeAgainPlan, ElectiveCodePlan, WeakLesson};
use super::progress::ProgressSummary;
use super::reading::{self, Estimate};
use super::review::{self, GAP_DAYS, MAX_NEW, NEW_PER_LESSON, TARGET};
use super::roadmap::{RoadmapElective, RoadmapNext};
use crate::content::Curriculum;
use crate::content::model::Difficulty;
use crate::email::{self, Mailer};
use crate::error::{AppError, AppResult};

/// Days of history the calendar shows: 18 weeks.
pub const CALENDAR_DAYS: i64 = 126;
/// A beat sooner than this after the last one is not counted.
const BEAT_GAP_SECONDS: i32 = 50;

fn stmt<I: IntoIterator<Item = Value>>(sql: &str, values: I) -> Statement {
    Statement::from_sql_and_values(DatabaseBackend::Postgres, sql, values)
}

#[derive(Debug, Serialize)]
pub struct Daily {
    /// Today where the learner is.
    pub day: NaiveDate,
    pub goal_minutes: i16,
    pub minutes: i16,
    pub goal_met: bool,
    pub streak: Streak,
    pub review: ReviewPlan,
    pub code: Option<CodePlan>,
    /// A solved problem due to be solved again, one a day ([`practice`]).
    pub code_again: Option<CodeAgainPlan>,
    /// An exercise from each enrolled elective track that has one to offer.
    pub elective_code: Vec<ElectiveCodePlan>,
    /// Lessons whose review questions the learner keeps missing.
    pub weak: Vec<WeakLesson>,
    /// The core roadmap's next lesson.
    pub lesson: Option<LessonPlan>,
    /// The next lesson of each elective track the learner is enrolled in
    /// and has not finished, in curriculum order.
    pub electives: Vec<ElectiveLessonPlan>,
    /// Days with anything on them, oldest first; a day not listed is empty.
    pub calendar: Vec<CalendarDay>,
    pub badges: Vec<Badge>,
    pub pace: Pace,
}

#[derive(Debug, Serialize)]
pub struct ReviewPlan {
    /// Questions answered today.
    pub done: usize,
    /// Questions waiting in today's review.
    pub remaining: usize,
}

#[derive(Debug, Serialize)]
pub struct CodePlan {
    /// `problem` or `exercise`.
    pub kind: &'static str,
    pub slug: String,
    pub title: String,
    pub difficulty: Option<Difficulty>,
    /// Where to open it in the app.
    pub path: String,
    /// The learner submitted an attempt at it today.
    pub attempted: bool,
    pub passed: bool,
}

#[derive(Debug, Serialize)]
pub struct LessonPlan {
    pub slug: String,
    pub title: String,
    pub module_title: String,
    pub minutes: u32,
    /// Where reading continues and how long the rest should take.
    #[serde(flatten)]
    pub reading: Estimate,
    /// Read today: the learner reached a new section of this lesson today
    /// that counted as read, or finished a lesson of the same path (the
    /// core tracks, or this elective) today.
    pub done: bool,
}

/// How long the rest of the roadmap takes, at the pace the learner planned
/// and at the pace they have kept.
#[derive(Debug, Serialize, PartialEq)]
pub struct Pace {
    /// `users.weekly_hours`.
    pub planned_hours_per_week: f32,
    /// Minutes of active study over the last [`PACE_DAYS`] days, as hours a
    /// week; `None` with no minutes in that time.
    pub actual_hours_per_week: Option<f32>,
    /// Days the actual pace is measured over: [`PACE_DAYS`], or the days
    /// since the first day with study minutes when that is more recent (a
    /// week at least is divided by).
    pub measured_days: i64,
    pub remaining_hours: f32,
    pub weeks_at_planned: Option<f32>,
    pub weeks_at_actual: Option<f32>,
}

/// The window the actual pace is measured over.
pub const PACE_DAYS: i64 = 28;

/// An enrolled elective's next lesson: its track, then the lesson's own
/// fields, as in [`LessonPlan`].
#[derive(Debug, Serialize)]
pub struct ElectiveLessonPlan {
    pub track_slug: String,
    pub track_title: String,
    #[serde(flatten)]
    pub lesson: LessonPlan,
}

#[derive(Debug, Serialize, PartialEq, Eq)]
pub struct CalendarDay {
    pub day: NaiveDate,
    pub minutes: i16,
    /// A completed step that day: it counts toward the streak.
    pub active: bool,
    pub goal_met: bool,
    /// A missed day the streak forgave.
    pub frozen: bool,
}

#[derive(Debug, Serialize)]
pub struct Badge {
    pub id: &'static str,
    pub title: &'static str,
    pub description: &'static str,
    pub earned_at: Option<DateTime<Utc>>,
    /// Earned by this very request: the page may celebrate it once.
    pub new: bool,
}

/// What a badge is awarded for.
#[derive(Debug, Clone, Copy)]
enum Measure {
    LongestStreak,
    GoalDays,
    Solved,
    Lessons,
    Reviewed,
}

struct BadgeSpec {
    id: &'static str,
    title: &'static str,
    description: &'static str,
    measure: Measure,
    at_least: u64,
}

const fn badge(
    id: &'static str,
    title: &'static str,
    description: &'static str,
    measure: Measure,
    at_least: u64,
) -> BadgeSpec {
    BadgeSpec { id, title, description, measure, at_least }
}

/// Ids are stored (`badges.badge`): never rename one, add a new one.
const BADGES: &[BadgeSpec] = &[
    badge("streak-3", "Three in a row", "A 3-day streak", Measure::LongestStreak, 3),
    badge("streak-7", "A full week", "A 7-day streak", Measure::LongestStreak, 7),
    badge("streak-30", "A month of days", "A 30-day streak", Measure::LongestStreak, 30),
    badge("streak-100", "A hundred days", "A 100-day streak", Measure::LongestStreak, 100),
    badge("goal-1", "First full day", "Met your daily goal", Measure::GoalDays, 1),
    badge("goal-10", "Ten full days", "Met your daily goal on 10 days", Measure::GoalDays, 10),
    badge("goal-50", "Fifty full days", "Met your daily goal on 50 days", Measure::GoalDays, 50),
    badge("solved-1", "First solve", "Solved a problem", Measure::Solved, 1),
    badge("solved-10", "Ten solved", "Solved 10 problems", Measure::Solved, 10),
    badge("solved-50", "Fifty solved", "Solved 50 problems", Measure::Solved, 50),
    badge("solved-100", "A hundred solved", "Solved 100 problems", Measure::Solved, 100),
    badge("lessons-1", "First lesson", "Finished a lesson", Measure::Lessons, 1),
    badge("lessons-10", "Ten lessons", "Finished 10 lessons", Measure::Lessons, 10),
    badge("lessons-50", "Fifty lessons", "Finished 50 lessons", Measure::Lessons, 50),
    badge("review-50", "Kept fresh", "Answered 50 review questions", Measure::Reviewed, 50),
    badge("review-500", "Long memory", "Answered 500 review questions", Measure::Reviewed, 500),
];

/// One question of the text review, before it is answered.
#[derive(Debug, Serialize)]
pub struct ReviewQuestion {
    /// `<lesson key>#<n>`, as in [`review::question_id`].
    pub id: String,
    pub lesson: String,
    pub lesson_title: String,
    pub q: String,
    pub options: Vec<String>,
    /// Not yet on the schedule: the learner has not been asked it before.
    pub new: bool,
}

#[derive(Debug, Serialize)]
pub struct ReviewSession {
    pub done: usize,
    pub target: usize,
    pub questions: Vec<ReviewQuestion>,
}

#[derive(Debug, Serialize)]
pub struct ReviewAnswer {
    pub correct: bool,
    pub answer: usize,
    pub explanation: String,
    /// When the question comes back.
    pub due: NaiveDate,
}

#[derive(Debug, Serialize)]
pub struct Beat {
    pub minutes: i16,
    pub goal_minutes: i16,
    pub goal_met: bool,
}

#[derive(Clone)]
pub struct DailyService {
    db: DatabaseConnection,
    curriculum: Arc<Curriculum>,
}

/// Today's row of `study_days`.
#[derive(Default)]
struct Today {
    minutes: i16,
    reviewed: i16,
    goal_met: bool,
    /// Questions the review asked for the first time today.
    introduced: Vec<String>,
}

/// Today's reading, for the lesson steps.
#[derive(Default)]
struct ReadingToday {
    /// Lesson slug to its reading position and whether it moved today.
    positions: HashMap<String, (String, bool)>,
    /// Lessons finished today.
    completed_today: Vec<String>,
    /// `study_days.sections_read` today.
    sections_today: i16,
}

/// `study_days.introduced`, a JSON array of question ids.
fn introduced_from(row: &QueryResult) -> Result<Vec<String>, DbErr> {
    let value: serde_json::Value = row.try_get("", "introduced")?;
    Ok(serde_json::from_value(value).unwrap_or_default())
}

impl DailyService {
    pub fn new(db: DatabaseConnection, curriculum: Arc<Curriculum>) -> Self {
        Self { db, curriculum }
    }

    async fn study_today(&self, user_id: Uuid, day: NaiveDate) -> AppResult<Today> {
        let row = self
            .db
            .query_one_raw(stmt(
                "SELECT minutes, reviewed, goal_met, introduced FROM study_days WHERE user_id = $1 AND day = $2",
                [user_id.into(), day.into()],
            ))
            .await?;
        Ok(match row {
            Some(r) => Today {
                minutes: r.try_get("", "minutes")?,
                reviewed: r.try_get("", "reviewed")?,
                goal_met: r.try_get("", "goal_met")?,
                introduced: introduced_from(&r)?,
            },
            None => Today::default(),
        })
    }

    /// Counts a minute of study, unless one was counted under
    /// [`BEAT_GAP_SECONDS`] ago, and marks the goal met once it is.
    pub async fn beat(&self, user_id: Uuid) -> AppResult<Beat> {
        self.db
            .execute_raw(stmt(
                &format!(
                    "INSERT INTO study_days (user_id, day, minutes, last_beat_at, goal_met) \
                     SELECT u.id, {LOCAL_TODAY}, 1, now(), u.daily_minutes <= 1 FROM users u WHERE u.id = $1 \
                     ON CONFLICT (user_id, day) DO UPDATE SET \
                       minutes = LEAST(study_days.minutes + 1, 1440), last_beat_at = now(), \
                       goal_met = study_days.goal_met \
                         OR study_days.minutes + 1 >= (SELECT daily_minutes FROM users WHERE id = $1) \
                     WHERE study_days.last_beat_at IS NULL \
                        OR study_days.last_beat_at <= now() - make_interval(secs => $2)"
                ),
                [user_id.into(), BEAT_GAP_SECONDS.into()],
            ))
            .await?;
        let row = self
            .db
            .query_one_raw(stmt(
                &format!(
                    "SELECT u.daily_minutes, coalesce(s.minutes, 0::smallint) AS minutes, \
                            coalesce(s.goal_met, false) AS goal_met \
                     FROM users u LEFT JOIN study_days s ON s.user_id = u.id AND s.day = {LOCAL_TODAY} \
                     WHERE u.id = $1"
                ),
                [user_id.into()],
            ))
            .await?
            .ok_or(AppError::NotFound("user"))?;
        Ok(Beat {
            minutes: row.try_get("", "minutes")?,
            goal_minutes: row.try_get("", "daily_minutes")?,
            goal_met: row.try_get("", "goal_met")?,
        })
    }

    /// Everything the Today card, calendar and badges need. `next_lesson` is
    /// the core roadmap's; `electives` are the roadmap's elective tracks,
    /// of which the enrolled ones with a lesson left are offered too.
    /// `weekly_hours` and `remaining_hours` (the roadmap's) give the pace.
    #[allow(clippy::too_many_arguments)]
    pub async fn overview(
        &self,
        user_id: Uuid,
        goal_minutes: i16,
        progress: &ProgressSummary,
        next_lesson: Option<RoadmapNext>,
        electives: Vec<RoadmapElective>,
        weekly_hours: i16,
        remaining_hours: f32,
    ) -> AppResult<Daily> {
        let day = activity::today(&self.db, user_id).await?;
        let active = activity::days(&self.db, user_id, day).await?;
        let streak = activity::streak(&active, day);
        let today = self.study_today(user_id, day).await?;

        // A goal lowered below today's minutes is met already, even before
        // the next beat (or the profile update) stores it.
        let goal_met = today.goal_met || today.minutes >= goal_minutes;
        let mut study = self
            .db
            .query_all_raw(stmt(
                "SELECT day, minutes, goal_met FROM study_days WHERE user_id = $1 AND day > $2 ORDER BY day",
                [user_id.into(), (day - Duration::days(CALENDAR_DAYS)).into()],
            ))
            .await?
            .iter()
            .map(|r| Ok((r.try_get("", "day")?, (r.try_get("", "minutes")?, r.try_get("", "goal_met")?))))
            .collect::<Result<HashMap<NaiveDate, (i16, bool)>, DbErr>>()?;
        if let Some(entry) = study.get_mut(&day) {
            entry.1 = goal_met;
        }
        let calendar = calendar(day, &active, &streak.frozen, &study);

        let totals = self
            .db
            .query_one_raw(stmt(
                "SELECT count(*) FILTER (WHERE goal_met)::bigint AS goal_days, \
                        coalesce(sum(reviewed), 0)::bigint AS reviewed FROM study_days WHERE user_id = $1",
                [user_id.into()],
            ))
            .await?;
        let (goal_days, reviewed): (i64, i64) = match totals {
            Some(r) => (r.try_get("", "goal_days")?, r.try_get("", "reviewed")?),
            None => (0, 0),
        };
        let badges = self
            .award(user_id, |m| match m {
                Measure::LongestStreak => u64::from(streak.longest),
                Measure::GoalDays => u64::try_from(goal_days).unwrap_or(0),
                Measure::Solved => progress.problems_solved as u64,
                // Every finished lesson, on the learner's path or not.
                Measure::Lessons => progress.completed_slugs.len() as u64,
                Measure::Reviewed => u64::try_from(reviewed).unwrap_or(0),
            })
            .await?;

        let remaining = self.pick(user_id, day, today.reviewed as usize, &today.introduced).await?.len();
        let code_again = practice::code_again(&self.db, &self.curriculum, user_id, day).await?;
        let code = self.code(user_id, day, progress, code_again.as_ref().map(|c| c.slug.as_str())).await?;
        let elective_code =
            practice::elective_code(&self.db, &self.curriculum, user_id, day, progress, &electives).await?;
        let weak = practice::weak(&self.db, &self.curriculum, user_id).await?;
        let read = self.reading_today(user_id, day).await?;
        let lesson = next_lesson.map(|n| self.lesson_plan(n, &read, None));
        let electives = electives
            .into_iter()
            .filter(|e| e.enrolled)
            .filter_map(|e| {
                let lesson = self.lesson_plan(e.next_lesson?, &read, Some(&e.track_slug));
                Some(ElectiveLessonPlan { track_slug: e.track_slug, track_title: e.track_title, lesson })
            })
            .collect();
        let pace = self.pace(user_id, day, weekly_hours, remaining_hours).await?;
        Ok(Daily {
            day,
            goal_minutes,
            minutes: today.minutes,
            goal_met,
            streak,
            review: ReviewPlan { done: today.reviewed as usize, remaining },
            code,
            code_again,
            elective_code,
            weak,
            lesson,
            electives,
            calendar,
            badges,
            pace,
        })
    }

    /// The lesson step: where to continue and whether it is done today.
    /// `elective` is the track of an elective's step, `None` for the core.
    fn lesson_plan(&self, next: RoadmapNext, read: &ReadingToday, elective: Option<&str>) -> LessonPlan {
        let lesson = self.curriculum.lesson(&next.slug);
        let position = read.positions.get(&next.slug);
        let reading =
            lesson.as_deref().map_or_else(Estimate::default, |l| reading::estimate(l, position.map(|p| p.0.as_str())));
        let read_here = position.is_some_and(|p| p.1) && read.sections_today > 0;
        let finished_on_path = read.completed_today.iter().any(|slug| {
            self.curriculum.lesson(slug).is_some_and(|l| match elective {
                Some(track) => l.track_slug == track,
                None => self.curriculum.track(&l.track_slug).is_some_and(|t| !t.elective),
            })
        });
        LessonPlan {
            minutes: lesson.map(|l| l.summary.minutes).unwrap_or_default(),
            slug: next.slug,
            title: next.title,
            module_title: next.module_title,
            reading,
            done: read_here || finished_on_path,
        }
    }

    /// Reading positions, which moved today, the lessons finished today and
    /// the sections counted as read today.
    async fn reading_today(&self, user_id: Uuid, day: NaiveDate) -> AppResult<ReadingToday> {
        let rows = self
            .db
            .query_all_raw(stmt(
                "SELECT p.lesson_slug, p.read_position, \
                   COALESCE((p.read_position_at AT TIME ZONE COALESCE(u.timezone, 'UTC'))::date = $2, false) AS moved, \
                   COALESCE((p.completed_at AT TIME ZONE COALESCE(u.timezone, 'UTC'))::date = $2, false) AS finished \
                 FROM lesson_progress p JOIN users u ON u.id = p.user_id \
                 WHERE p.user_id = $1 AND (p.read_position IS NOT NULL OR p.completed_at IS NOT NULL)",
                [user_id.into(), day.into()],
            ))
            .await?;
        let mut read = ReadingToday::default();
        for r in rows {
            let slug: String = r.try_get("", "lesson_slug")?;
            if r.try_get("", "finished")? {
                read.completed_today.push(slug.clone());
            }
            if let Some(id) = r.try_get::<Option<String>>("", "read_position")? {
                read.positions.insert(slug, (id, r.try_get("", "moved")?));
            }
        }
        read.sections_today = self
            .db
            .query_one_raw(stmt(
                "SELECT sections_read FROM study_days WHERE user_id = $1 AND day = $2",
                [user_id.into(), day.into()],
            ))
            .await?
            .map(|r| r.try_get("", "sections_read"))
            .transpose()?
            .unwrap_or(0);
        Ok(read)
    }

    /// The pace figures, from the study minutes of the last [`PACE_DAYS`].
    async fn pace(&self, user_id: Uuid, day: NaiveDate, weekly_hours: i16, remaining_hours: f32) -> AppResult<Pace> {
        let row = self
            .db
            .query_one_raw(stmt(
                "SELECT COALESCE(sum(minutes) FILTER (WHERE day > $2 AND day <= $3), 0)::bigint AS recent, \
                        min(day) FILTER (WHERE minutes > 0) AS first \
                 FROM study_days WHERE user_id = $1",
                [user_id.into(), (day - Duration::days(PACE_DAYS)).into(), day.into()],
            ))
            .await?;
        let (recent, first): (i64, Option<NaiveDate>) = match row {
            Some(r) => (r.try_get("", "recent")?, r.try_get("", "first")?),
            None => (0, None),
        };
        Ok(pace(day, weekly_hours, remaining_hours, recent, first))
    }

    /// Inserts the badges the learner has reached and returns the catalogue
    /// with what they hold.
    async fn award(&self, user_id: Uuid, value: impl Fn(Measure) -> u64) -> AppResult<Vec<Badge>> {
        let mut held: HashMap<String, DateTime<Utc>> = self
            .db
            .query_all_raw(stmt("SELECT badge, earned_at FROM badges WHERE user_id = $1", [user_id.into()]))
            .await?
            .iter()
            .map(|r| Ok((r.try_get("", "badge")?, r.try_get("", "earned_at")?)))
            .collect::<Result<_, DbErr>>()?;
        let mut new = HashSet::new();
        for spec in BADGES {
            if held.contains_key(spec.id) || value(spec.measure) < spec.at_least {
                continue;
            }
            // A concurrent request may have awarded it: only the one whose
            // insert lands calls it new.
            let row = self
                .db
                .query_one_raw(stmt(
                    "INSERT INTO badges (user_id, badge) VALUES ($1, $2) ON CONFLICT DO NOTHING RETURNING earned_at",
                    [user_id.into(), spec.id.into()],
                ))
                .await?;
            match row {
                Some(r) => {
                    held.insert(spec.id.to_string(), r.try_get("", "earned_at")?);
                    new.insert(spec.id);
                }
                None => {
                    held.insert(spec.id.to_string(), Utc::now());
                }
            }
        }
        Ok(BADGES
            .iter()
            .map(|s| Badge {
                id: s.id,
                title: s.title,
                description: s.description,
                earned_at: held.get(s.id).copied(),
                new: new.contains(s.id),
            })
            .collect())
    }

    /// The coding step: what the learner last submitted today, or else an
    /// unsolved problem to try. Unsolved problems whose lesson is finished
    /// come first, so practice follows what was learned. Once every problem
    /// is solved there is none: solved ones come back through
    /// [`practice::code_again`], and today's problem there (`again`) is left
    /// to that step rather than shown twice.
    async fn code(
        &self,
        user_id: Uuid,
        day: NaiveDate,
        progress: &ProgressSummary,
        again: Option<&str>,
    ) -> AppResult<Option<CodePlan>> {
        let row = self
            .db
            .query_one_raw(stmt(
                "SELECT s.target_kind, s.target_slug, bool_or(s.passed) AS passed \
                 FROM submissions s JOIN users u ON u.id = s.user_id \
                 WHERE s.user_id = $1 AND (s.created_at AT TIME ZONE COALESCE(u.timezone, 'UTC'))::date = $2 \
                   AND NOT (s.target_kind = 'problem' AND s.target_slug = $3) \
                 GROUP BY s.target_kind, s.target_slug ORDER BY max(s.created_at) DESC LIMIT 1",
                [user_id.into(), day.into(), again.unwrap_or_default().into()],
            ))
            .await?;
        if let Some(r) = row {
            let (kind, slug, passed): (String, String, bool) =
                (r.try_get("", "target_kind")?, r.try_get("", "target_slug")?, r.try_get("", "passed")?);
            if let Some(plan) = self.attempted(&kind, &slug, passed) {
                return Ok(Some(plan));
            }
        }
        let solved: HashSet<&str> = progress.solved_problem_slugs.iter().map(String::as_str).collect();
        let finished: HashSet<&str> = progress.completed_slugs.iter().map(String::as_str).collect();
        let problems = &self.curriculum.problems;
        let unsolved = || problems.iter().filter(|p| !solved.contains(p.slug.as_str()));
        let pick = unsolved()
            .find(|p| p.lesson.as_deref().is_some_and(|l| finished.contains(l)))
            .or_else(|| unsolved().next());
        Ok(pick.map(|problem| CodePlan {
            kind: "problem",
            slug: problem.slug.clone(),
            title: problem.title.clone(),
            difficulty: Some(problem.difficulty.clone()),
            path: format!("/practice/{}", problem.slug),
            attempted: false,
            passed: false,
        }))
    }

    /// The plan entry for something submitted today; `None` if the content
    /// it names has since gone.
    fn attempted(&self, kind: &str, slug: &str, passed: bool) -> Option<CodePlan> {
        if kind == "problem" {
            let p = self.curriculum.problem(slug)?;
            return Some(CodePlan {
                kind: "problem",
                slug: p.slug.clone(),
                title: p.title.clone(),
                difficulty: Some(p.difficulty.clone()),
                path: format!("/practice/{}", p.slug),
                attempted: true,
                passed,
            });
        }
        let (lesson_slug, id) = slug.split_once('#')?;
        let lesson = self.curriculum.lesson(lesson_slug)?;
        let exercise = lesson.exercises.iter().find(|e| e.id == id)?;
        Some(CodePlan {
            kind: "exercise",
            slug: slug.to_string(),
            title: exercise.title.clone(),
            difficulty: None,
            path: format!("/learn/{lesson_slug}#{}", practice::exercise_anchor(id)),
            attempted: true,
            passed,
        })
    }

    /// Today's review as text: what is left of it.
    pub async fn review(&self, user_id: Uuid) -> AppResult<ReviewSession> {
        let day = activity::today(&self.db, user_id).await?;
        let today = self.study_today(user_id, day).await?;
        let done = today.reviewed as usize;
        let questions = self
            .pick(user_id, day, done, &today.introduced)
            .await?
            .into_iter()
            .filter_map(|(id, box_)| {
                let (lesson_slug, n) = parse(&id)?;
                let lesson = self.curriculum.lesson(lesson_slug)?;
                let q = lesson.quiz.as_ref()?.questions.get(n - 1)?;
                Some(ReviewQuestion {
                    lesson: lesson_slug.to_string(),
                    lesson_title: lesson.summary.title.clone(),
                    q: q.q.clone(),
                    options: q.options.clone(),
                    new: box_ == 0,
                    id,
                })
            })
            .collect();
        Ok(ReviewSession { done, target: TARGET, questions })
    }

    /// Question ids for the rest of today's review, with their box (0 for a
    /// new one): what is due, lowest box first, topped up with questions
    /// from recently studied lessons ([`select`]). `done` questions were
    /// answered today, `introduced` of them new.
    async fn pick(
        &self,
        user_id: Uuid,
        day: NaiveDate,
        done: usize,
        introduced: &[String],
    ) -> AppResult<Vec<(String, i16)>> {
        if done >= TARGET {
            return Ok(Vec::new());
        }
        let exists = |id: &str| {
            parse(id).is_some_and(|(lesson, n)| {
                self.curriculum.lesson(lesson).is_some_and(|l| l.quiz.as_ref().is_some_and(|q| n <= q.questions.len()))
            })
        };
        let rows = self
            .db
            .query_all_raw(stmt(
                "SELECT question, box, due <= $2 AS is_due FROM review_items WHERE user_id = $1 ORDER BY box, due",
                [user_id.into(), day.into()],
            ))
            .await?;
        let mut known = HashSet::new();
        let mut due = Vec::new();
        for r in rows {
            let question: String = r.try_get("", "question")?;
            if r.try_get::<bool>("", "is_due")? && exists(&question) {
                due.push((question.clone(), r.try_get::<i16>("", "box")?));
            }
            known.insert(question);
        }
        let mut fresh = Vec::new();
        for lesson_slug in review::studied_lessons(&self.db, user_id).await? {
            let Some(lesson) = self.curriculum.lesson(&lesson_slug) else { continue };
            let count = lesson.quiz.as_ref().map_or(0, |q| q.questions.len());
            let unseen: Vec<String> = (1..=count)
                .map(|n| review::question_id(&lesson_slug, n as u32))
                .filter(|id| !known.contains(id))
                .collect();
            if !unseen.is_empty() {
                fresh.push((lesson_slug, unseen));
            }
        }
        Ok(select(due, fresh, done, introduced))
    }

    /// Grades one review question and reschedules it: right moves it up a
    /// box (a new question starts in box 2), wrong sends it to box 1, due
    /// tomorrow. At most [`TARGET`] answers count a day, and a question new
    /// to the learner only within the day's caps ([`may_introduce`]); past
    /// those the answer is refused. Answering counts as activity for the
    /// streak.
    pub async fn answer(&self, user_id: Uuid, question: &str, chosen: usize) -> AppResult<ReviewAnswer> {
        let (lesson_slug, n) = parse(question).ok_or(AppError::NotFound("question"))?;
        let lesson = self.curriculum.lesson(lesson_slug).ok_or(AppError::NotFound("question"))?;
        let q =
            lesson.quiz.as_ref().and_then(|quiz| quiz.questions.get(n - 1)).ok_or(AppError::NotFound("question"))?;
        let day = activity::today(&self.db, user_id).await?;
        let txn = self.db.begin().await?;
        // The day's row is locked first: answers from one learner queue here,
        // so each sees what the one before it wrote. Two answers to the same
        // new question cannot both count (the second finds it scheduled, not
        // due), and concurrent answers cannot pass the day's caps.
        txn.execute_raw(stmt(
            "INSERT INTO study_days (user_id, day) VALUES ($1, $2) ON CONFLICT (user_id, day) DO NOTHING",
            [user_id.into(), day.into()],
        ))
        .await?;
        let today = txn
            .query_one_raw(stmt(
                "SELECT reviewed, introduced FROM study_days WHERE user_id = $1 AND day = $2 FOR UPDATE",
                [user_id.into(), day.into()],
            ))
            .await?
            .ok_or(AppError::NotFound("study day"))?;
        let row = txn
            .query_one_raw(stmt(
                "SELECT box, due FROM review_items WHERE user_id = $1 AND question = $2 FOR UPDATE",
                [user_id.into(), question.into()],
            ))
            .await?;
        let is_new = row.is_none();
        let current = match row {
            Some(r) => {
                if r.try_get::<NaiveDate>("", "due")? > day {
                    return Err(AppError::validation("that question is not due yet"));
                }
                r.try_get::<i16>("", "box")?
            }
            None => 1,
        };
        let reviewed: i16 = today.try_get("", "reviewed")?;
        if reviewed as usize >= TARGET {
            return Err(AppError::validation(REVIEW_FINISHED));
        }
        if is_new && !may_introduce(lesson_slug, &introduced_from(&today)?) {
            return Err(AppError::validation(NO_NEW_QUESTIONS));
        }
        txn.execute_raw(stmt(
            "UPDATE study_days SET reviewed = reviewed + 1, \
               introduced = CASE WHEN $3 THEN introduced || jsonb_build_array($4::text) ELSE introduced END \
             WHERE user_id = $1 AND day = $2",
            [user_id.into(), day.into(), is_new.into(), question.into()],
        ))
        .await?;
        let correct = chosen == q.answer;
        let box_ = if correct { Ord::min(current + 1, GAP_DAYS.len() as i16) } else { 1 };
        let due = day + review::gap(box_);
        review::schedule(&txn, user_id, question, box_, due).await?;
        if !correct {
            review::lapse(&txn, user_id, question).await?;
        }
        activity::record(&txn, user_id).await?;
        txn.commit().await?;
        Ok(ReviewAnswer { correct, answer: q.answer, explanation: q.explanation.clone(), due })
    }

    /// Reminds every learner whose reminder hour has come (their own time
    /// zone) and whose goal for the day is still open, through every channel
    /// they have: email when the mailer is set up and their address is
    /// confirmed, and a notification to each device where they turned
    /// notifications on when push is set up. A learner with neither is left
    /// alone. Each learner is claimed for the day before sending, so
    /// replicas and restarts never send twice; a failed send is not retried.
    /// Returns how many learners at least one reminder reached.
    pub async fn send_reminders(
        &self,
        mailer: &Mailer,
        push: &super::push::PushService,
        origin: &str,
    ) -> AppResult<usize> {
        if !mailer.enabled() && !push.enabled() {
            return Ok(0);
        }
        // The round runs hourly but not on the hour, so the hour after the
        // chosen one still counts.
        let rows = self
            .db
            .query_all_raw(stmt(
                &format!(
                    "UPDATE users u SET reminded_on = {LOCAL_TODAY} \
                     WHERE u.reminder_hour IS NOT NULL \
                       AND (($1 AND u.email_verified_at IS NOT NULL) \
                            OR ($2 AND EXISTS (SELECT 1 FROM push_subscriptions p WHERE p.user_id = u.id))) \
                       AND extract(hour FROM now() AT TIME ZONE COALESCE(u.timezone, 'UTC'))::int - u.reminder_hour \
                           BETWEEN 0 AND 1 \
                       AND u.reminded_on IS DISTINCT FROM {LOCAL_TODAY} \
                       AND NOT EXISTS (SELECT 1 FROM study_days s \
                                       WHERE s.user_id = u.id AND s.day = {LOCAL_TODAY} AND s.goal_met) \
                     RETURNING u.id, u.email, u.display_name, u.daily_minutes, {LOCAL_TODAY} AS today, \
                               ($1 AND u.email_verified_at IS NOT NULL) AS by_email"
                ),
                [mailer.enabled().into(), push.enabled().into()],
            ))
            .await?;
        let mut reached = 0;
        for r in rows {
            let (id, to, name): (Uuid, String, String) =
                (r.try_get("", "id")?, r.try_get("", "email")?, r.try_get("", "display_name")?);
            let (goal, today): (i16, NaiveDate) = (r.try_get("", "daily_minutes")?, r.try_get("", "today")?);
            let days = activity::days(&self.db, id, today).await?;
            let streak = activity::streak(&days, today);
            let active_today = days.contains(&today);
            let mut ok = false;
            if r.try_get::<bool>("", "by_email")? {
                match mailer.send(&reminder(&to, &name, goal, streak.days, active_today, origin)).await {
                    Ok(()) => ok = true,
                    Err(e) => tracing::warn!(error = %e, "daily reminder email failed"),
                }
            }
            if push.enabled() {
                let how = super::push::Delivery { ttl: std::time::Duration::from_secs(4 * 3600), topic: Some("daily") };
                match push.send(id, &reminder_notification(goal, streak.days, active_today, origin), how).await {
                    Ok(sent) => ok |= sent.delivered > 0,
                    Err(e) => tracing::warn!(error = %e, "daily reminder notification failed"),
                }
            }
            reached += usize::from(ok);
        }
        Ok(reached)
    }
}

/// Marks today's goal met when today's minutes already reach the learner's
/// goal, as after the goal is lowered. A met day is never un-marked.
pub(crate) async fn mark_goal_if_reached<C: ConnectionTrait>(db: &C, user_id: Uuid) -> AppResult<()> {
    db.execute_raw(stmt(
        &format!(
            "UPDATE study_days s SET goal_met = true FROM users u \
             WHERE u.id = $1 AND s.user_id = u.id AND s.day = {LOCAL_TODAY} \
               AND NOT s.goal_met AND s.minutes >= u.daily_minutes"
        ),
        [user_id.into()],
    ))
    .await?;
    Ok(())
}

/// The refusal once today's review has had [`TARGET`] answers.
pub const REVIEW_FINISHED: &str = "today's review is finished";
/// The refusal for a question new to the learner once the day's new
/// questions are used up.
pub const NO_NEW_QUESTIONS: &str = "no more new review questions today";

/// Whether one more question from `lesson` may be asked for the first time
/// today, given those `introduced` already: at most [`MAX_NEW`] a day, and
/// [`NEW_PER_LESSON`] of them from one lesson.
fn may_introduce(lesson: &str, introduced: &[String]) -> bool {
    let from_lesson = introduced.iter().filter(|id| parse(id).is_some_and(|(l, _)| l == lesson)).count();
    introduced.len() < MAX_NEW && from_lesson < NEW_PER_LESSON
}

/// The rest of today's review: `due` questions (scheduled and due, in
/// order, with their box) first, then new ones from `fresh` (per lesson,
/// most recently studied first, the questions not yet scheduled) within
/// the day's caps, counting the `introduced` ones answered already. At most
/// [`TARGET`] less the `done` answers in all.
fn select(
    due: Vec<(String, i16)>,
    fresh: Vec<(String, Vec<String>)>,
    done: usize,
    introduced: &[String],
) -> Vec<(String, i16)> {
    let slots = TARGET.saturating_sub(done);
    let mut picked: Vec<(String, i16)> = due.into_iter().take(slots).collect();
    let mut asked = introduced.to_vec();
    for (lesson, questions) in fresh {
        for id in questions {
            if picked.len() >= slots || !may_introduce(&lesson, &asked) {
                break;
            }
            asked.push(id.clone());
            picked.push((id, 0));
        }
    }
    picked
}

/// Splits `<lesson key>#<n>` into the lesson and the 1-based question number.
fn parse(question: &str) -> Option<(&str, usize)> {
    let (lesson, n) = question.rsplit_once('#')?;
    let n: usize = n.parse().ok()?;
    (n >= 1).then_some((lesson, n))
}

/// The pace figures on `today`: `recent` minutes studied in the last
/// [`PACE_DAYS`] days, the first day with minutes `first`. A learner who
/// began more recently is measured over the days since, as at least a week.
fn pace(today: NaiveDate, weekly_hours: i16, remaining_hours: f32, recent: i64, first: Option<NaiveDate>) -> Pace {
    let tenth = |x: f32| (x * 10.0).round() / 10.0;
    let measured_days = first.map_or(PACE_DAYS, |f| ((today - f).num_days() + 1).clamp(1, PACE_DAYS));
    let weeks = (measured_days as f32 / 7.0).max(1.0);
    let actual = (recent > 0).then(|| recent as f32 / 60.0 / weeks);
    let planned = f32::from(weekly_hours);
    let weeks_at = |per_week: f32| (per_week > 0.0).then(|| tenth(remaining_hours / per_week));
    Pace {
        planned_hours_per_week: planned,
        actual_hours_per_week: actual.map(tenth),
        measured_days,
        remaining_hours,
        weeks_at_planned: weeks_at(planned),
        weeks_at_actual: actual.and_then(weeks_at),
    }
}

fn calendar(
    today: NaiveDate,
    active: &[NaiveDate],
    frozen: &[NaiveDate],
    study: &HashMap<NaiveDate, (i16, bool)>,
) -> Vec<CalendarDay> {
    let from = today - Duration::days(CALENDAR_DAYS - 1);
    let active: HashSet<&NaiveDate> = active.iter().collect();
    let mut days: Vec<NaiveDate> = active
        .iter()
        .copied()
        .chain(frozen)
        .chain(study.keys())
        .copied()
        .filter(|d| *d >= from && *d <= today)
        .collect::<HashSet<_>>()
        .into_iter()
        .collect();
    days.sort_unstable();
    days.into_iter()
        .map(|day| {
            let (minutes, goal_met) = study.get(&day).copied().unwrap_or_default();
            CalendarDay { day, minutes, active: active.contains(&day), goal_met, frozen: frozen.contains(&day) }
        })
        .collect()
}

/// The reminder's message, one paragraph each: the goal, and the streak
/// when today would break it.
fn reminder_paragraphs(goal: i16, streak: u32, active_today: bool) -> Vec<String> {
    let mut paragraphs = vec![format!(
        "Your {goal} minutes for today are still open. A short review and one coding problem will cover most of it."
    )];
    if streak > 0 && !active_today {
        let days = if streak == 1 { "1 day".to_string() } else { format!("{streak} days") };
        paragraphs.push(format!("Your streak is at {days}. Finishing any step today keeps it going."));
    }
    paragraphs
}

const REMINDER_TITLE: &str = "Your Ascend study for today";

/// The reminder as a notification: the same message, opening today's plan.
/// Its tag makes a new day's reminder replace one still on the screen.
fn reminder_notification(goal: i16, streak: u32, active_today: bool, origin: &str) -> super::push::Notification {
    super::push::Notification {
        title: REMINDER_TITLE.into(),
        body: reminder_paragraphs(goal, streak, active_today).join(" "),
        tag: "daily-reminder".into(),
        url: format!("{origin}/dashboard"),
    }
}

fn reminder(to: &str, name: &str, goal: i16, streak: u32, active_today: bool, origin: &str) -> email::Email {
    let paragraphs = reminder_paragraphs(goal, streak, active_today);
    email::notice(
        to,
        REMINDER_TITLE,
        &format!("Hi {name},"),
        &paragraphs,
        &format!("{origin}/dashboard"),
        "Open today's plan",
        &format!("You asked for this reminder. To stop it, turn it off on your profile: {origin}/profile"),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(s: &str) -> NaiveDate {
        NaiveDate::parse_from_str(s, "%Y-%m-%d").unwrap()
    }

    #[test]
    fn question_ids_split_at_the_last_hash() {
        assert_eq!(parse("basics/intro/hello#2"), Some(("basics/intro/hello", 2)));
        assert_eq!(parse("basics/intro/hello#0"), None);
        assert_eq!(parse("basics/intro/hello"), None);
        assert_eq!(parse("a#b#3"), Some(("a#b", 3)));
    }

    #[test]
    fn the_calendar_lists_only_days_with_something_on_them() {
        let today = d("2026-09-26");
        let study = HashMap::from([(d("2026-09-25"), (20, true)), (d("2026-01-01"), (5, false))]);
        let days = calendar(today, &[d("2026-09-23"), d("2026-09-25")], &[d("2026-09-24")], &study);
        assert_eq!(
            days,
            vec![
                CalendarDay { day: d("2026-09-23"), minutes: 0, active: true, goal_met: false, frozen: false },
                CalendarDay { day: d("2026-09-24"), minutes: 0, active: false, goal_met: false, frozen: true },
                CalendarDay { day: d("2026-09-25"), minutes: 20, active: true, goal_met: true, frozen: false },
            ],
            "January is outside the window"
        );
    }

    fn ids(lesson: &str, ns: std::ops::RangeInclusive<u32>) -> Vec<String> {
        ns.map(|n| review::question_id(lesson, n)).collect()
    }

    fn new_ones(picked: &[(String, i16)]) -> Vec<String> {
        picked.iter().filter(|(_, b)| *b == 0).map(|(id, _)| id.clone()).collect()
    }

    #[test]
    fn new_questions_are_capped_per_lesson_and_per_day() {
        let fresh = vec![
            ("a".to_string(), ids("a", 1..=4)),
            ("b".to_string(), ids("b", 1..=4)),
            ("c".to_string(), ids("c", 1..=4)),
        ];
        let picked = select(Vec::new(), fresh, 0, &[]);
        assert_eq!(new_ones(&picked), ["a#1", "a#2", "b#1", "b#2", "c#1"], "two a lesson, five a day");
    }

    #[test]
    fn the_caps_hold_across_calls_in_one_day() {
        // The learner answered a#1 and a#2; both are now scheduled, so the
        // lesson offers its next two. Neither may be asked today.
        let introduced = ids("a", 1..=2);
        let picked = select(Vec::new(), vec![("a".to_string(), ids("a", 3..=6))], 2, &introduced);
        assert!(picked.is_empty(), "{picked:?}");

        // Five new from three lessons: no more today, from any lesson.
        let introduced = [ids("a", 1..=2), ids("b", 1..=2), ids("c", 1..=1)].concat();
        let picked = select(Vec::new(), vec![("d".to_string(), ids("d", 1..=2))], 5, &introduced);
        assert!(picked.is_empty(), "{picked:?}");

        // One from a lesson leaves room for one more from it.
        let picked = select(Vec::new(), vec![("a".to_string(), ids("a", 2..=4))], 1, &ids("a", 1..=1));
        assert_eq!(new_ones(&picked), ["a#2"]);
        assert!(may_introduce("b", &ids("a", 1..=2)) && !may_introduce("a", &ids("a", 1..=2)));
    }

    #[test]
    fn due_questions_are_not_limited_by_the_new_caps() {
        let due: Vec<(String, i16)> = ids("a", 1..=6).into_iter().map(|id| (id, 2)).collect();
        let introduced = [ids("x", 1..=2), ids("y", 1..=2), ids("z", 1..=1)].concat();
        let picked = select(due, vec![("b".to_string(), ids("b", 1..=2))], 0, &introduced);
        assert_eq!(picked.len(), 6);
        assert!(new_ones(&picked).is_empty());
    }

    #[test]
    fn the_review_stops_at_the_target() {
        let due: Vec<(String, i16)> = ids("a", 1..=10).into_iter().map(|id| (id, 1)).collect();
        assert_eq!(select(due.clone(), Vec::new(), 0, &[]).len(), TARGET);
        assert_eq!(select(due.clone(), Vec::new(), 5, &[]).len(), TARGET - 5);
        assert!(select(due, vec![("b".to_string(), ids("b", 1..=2))], TARGET, &[]).is_empty());
        // Due ones fill the slots before new ones.
        let due: Vec<(String, i16)> = ids("a", 1..=7).into_iter().map(|id| (id, 1)).collect();
        let picked = select(due, vec![("b".to_string(), ids("b", 1..=2))], 0, &[]);
        assert_eq!(picked.len(), TARGET);
        assert_eq!(new_ones(&picked), ["b#1"]);
    }

    #[test]
    fn badge_ids_are_unique_and_fit_the_column() {
        let ids: HashSet<&str> = BADGES.iter().map(|b| b.id).collect();
        assert_eq!(ids.len(), BADGES.len());
        assert!(BADGES.iter().all(|b| b.id.len() <= 32));
    }

    #[test]
    fn the_reminder_mentions_the_streak_only_when_it_is_at_stake() {
        let at_stake = reminder("a@example.com", "Ada", 15, 4, false, "https://ascend.test");
        assert!(at_stake.text.contains("15 minutes") && at_stake.text.contains("4 days"));
        assert!(at_stake.text.contains("https://ascend.test/profile"));
        let safe = reminder("a@example.com", "Ada", 15, 4, true, "https://ascend.test");
        assert!(!safe.text.contains("streak"));
    }

    #[test]
    fn the_pace_divides_recent_minutes_by_the_weeks_they_cover() {
        let today = d("2026-12-19");
        // 504 minutes over four weeks: 2.1 hours a week.
        let p = pace(today, 8, 298.7, 504, Some(d("2026-01-01")));
        assert_eq!(p.measured_days, 28);
        assert_eq!(p.actual_hours_per_week, Some(2.1));
        assert_eq!(p.weeks_at_planned, Some(37.3));
        assert_eq!(p.weeks_at_actual, Some(142.2));

        // Begun 14 days ago: two weeks, not four.
        let p = pace(today, 8, 10.0, 240, Some(d("2026-12-06")));
        assert_eq!((p.measured_days, p.actual_hours_per_week, p.weeks_at_actual), (14, Some(2.0), Some(5.0)));

        // Begun today: a week at least.
        let p = pace(today, 8, 10.0, 60, Some(today));
        assert_eq!((p.measured_days, p.actual_hours_per_week), (1, Some(1.0)));

        // No minutes: no actual pace.
        let p = pace(today, 0, 10.0, 0, None);
        assert_eq!((p.actual_hours_per_week, p.weeks_at_actual, p.weeks_at_planned), (None, None, None));
    }

    #[test]
    fn the_reminder_notification_says_what_the_email_says() {
        let n = reminder_notification(15, 1, false, "https://ascend.test");
        assert_eq!(n.title, "Your Ascend study for today");
        assert_eq!(
            n.body,
            "Your 15 minutes for today are still open. A short review and one coding problem will cover most of it. \
             Your streak is at 1 day. Finishing any step today keeps it going."
        );
        assert_eq!((n.tag.as_str(), n.url.as_str()), ("daily-reminder", "https://ascend.test/dashboard"));
        assert!(!reminder_notification(15, 1, true, "https://ascend.test").body.contains("streak"));
    }
}

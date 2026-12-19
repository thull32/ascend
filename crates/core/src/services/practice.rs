//! Coding practice that comes back, and weak spots.
//!
//! * **Solved problems come back.** A problem solved once says little about
//!   whether it could be solved again a month later, so each solved problem
//!   sits on a Leitner schedule (`practice_reviews`), like the quiz
//!   questions in [`super::review`] but with longer gaps ([`GAP_DAYS`]). The
//!   first pass puts it in box 1; a pass once it is due moves it up a box; a
//!   pass before it is due changes nothing, so solving early does not
//!   advance it. A failing attempt never changes the schedule. The daily
//!   plan offers one due problem a day ([`code_again`]).
//! * **Elective exercises.** Each elective track the learner joined offers
//!   an exercise from the lessons they have opened ([`elective_code`]).
//! * **Weak spots.** `review_items.lapses` counts the misses of each review
//!   question; [`weak`] names the lessons whose questions are missed most.
use std::collections::{HashMap, HashSet};

use chrono::{DateTime, Days, NaiveDate, Utc};
use sea_orm::*;
use serde::Serialize;
use uuid::Uuid;

use super::activity;
use super::progress::ProgressSummary;
use super::roadmap::RoadmapElective;
use crate::content::Curriculum;
use crate::content::model::Difficulty;
use crate::error::AppResult;

/// Days until a problem in box b (1-based) is due again.
pub const GAP_DAYS: [u64; 5] = [3, 7, 21, 60, 120];
/// The most lessons [`weak`] names.
pub const WEAK_LESSONS: usize = 3;
/// A lesson's questions must have been missed this often in all to count as
/// a weak spot.
pub const WEAK_MIN_MISSES: i64 = 2;
/// Questions above this box have been answered right often enough since
/// their misses that they no longer count.
pub const WEAK_MAX_BOX: i16 = 3;

fn stmt<I: IntoIterator<Item = Value>>(sql: &str, values: I) -> Statement {
    Statement::from_sql_and_values(DatabaseBackend::Postgres, sql, values)
}

pub fn gap(box_: i16) -> Days {
    Days::new(GAP_DAYS[(box_.clamp(1, GAP_DAYS.len() as i16) - 1) as usize])
}

/// What a passing solve did to the problem's schedule.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Change {
    /// The first solve: the problem joined the schedule in box 1.
    Scheduled,
    /// Solved again once due: up a box.
    Advanced,
    /// Solved before it was due: left as it was.
    Unchanged,
}

/// A problem's place on the schedule after a passing solve.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Schedule {
    pub change: Change,
    #[serde(rename = "box")]
    pub box_: i16,
    /// The learner's local day the problem should be solved again.
    pub due: NaiveDate,
}

/// The scheduling rule. `current` is the problem's (box, due) if it is on
/// the schedule; `today` is the learner's local day.
pub fn after_pass(current: Option<(i16, NaiveDate)>, today: NaiveDate) -> Schedule {
    match current {
        None => Schedule { change: Change::Scheduled, box_: 1, due: today + gap(1) },
        Some((box_, due)) if due <= today => {
            let next = Ord::min(box_ + 1, GAP_DAYS.len() as i16);
            Schedule { change: Change::Advanced, box_: next, due: today + gap(next) }
        }
        Some((box_, due)) => Schedule { change: Change::Unchanged, box_, due },
    }
}

/// Applies [`after_pass`] for a passing submission of `problem`. The row is
/// locked while it is read and written, so two passes at once advance it
/// once.
pub(crate) async fn record_pass(db: &DatabaseConnection, user_id: Uuid, problem: &str) -> AppResult<Schedule> {
    let txn = db.begin().await?;
    let today = activity::today(&txn, user_id).await?;
    let row = txn
        .query_one_raw(stmt(
            "SELECT box, due FROM practice_reviews WHERE user_id = $1 AND problem_slug = $2 FOR UPDATE",
            [user_id.into(), problem.into()],
        ))
        .await?;
    let current = match row {
        Some(r) => Some((r.try_get::<i16>("", "box")?, r.try_get::<NaiveDate>("", "due")?)),
        None => None,
    };
    let next = after_pass(current, today);
    match next.change {
        Change::Scheduled => {
            txn.execute_raw(stmt(
                "INSERT INTO practice_reviews (user_id, problem_slug, box, due) VALUES ($1, $2, $3, $4) \
                 ON CONFLICT (user_id, problem_slug) DO NOTHING",
                [user_id.into(), problem.into(), next.box_.into(), next.due.into()],
            ))
            .await?;
        }
        Change::Advanced => {
            txn.execute_raw(stmt(
                "UPDATE practice_reviews SET box = $3, due = $4, solved_again_on = $5, updated_at = now() \
                 WHERE user_id = $1 AND problem_slug = $2",
                [user_id.into(), problem.into(), next.box_.into(), next.due.into(), today.into()],
            ))
            .await?;
        }
        Change::Unchanged => {}
    }
    txn.commit().await?;
    Ok(next)
}

/// The daily plan's "solve again" step.
#[derive(Debug, Serialize)]
pub struct CodeAgainPlan {
    pub slug: String,
    pub title: String,
    pub difficulty: Difficulty,
    /// Where to open it: the problem page, starting from the starter code
    /// while it is still to do.
    pub path: String,
    /// Days since the learner's latest passing attempt, in their own days.
    pub days_since_solved: Option<i32>,
    /// Solved problems due again today, this one included until it is done.
    pub due_count: usize,
    /// Solved again today. Only one a day is offered.
    pub done: bool,
    /// Once done: when it is due again.
    pub comes_back: Option<NaiveDate>,
}

/// One row of `practice_reviews`.
#[derive(Debug, Clone)]
struct Scheduled {
    slug: String,
    box_: i16,
    due: NaiveDate,
    solved_again_on: Option<NaiveDate>,
    updated_at: DateTime<Utc>,
}

/// Today's "solve again" problem, and whether it is done: the one solved
/// again today if there is one (the latest), else the most overdue, lowest
/// box first.
fn choose(rows: &[Scheduled], today: NaiveDate) -> Option<(&Scheduled, bool)> {
    if let Some(done) = rows.iter().filter(|r| r.solved_again_on == Some(today)).max_by_key(|r| r.updated_at) {
        return Some((done, true));
    }
    rows.iter()
        .filter(|r| r.due <= today)
        .min_by(|a, b| (a.due, a.box_, &a.slug).cmp(&(b.due, b.box_, &b.slug)))
        .map(|r| (r, false))
}

pub async fn code_again(
    db: &DatabaseConnection,
    curriculum: &Curriculum,
    user_id: Uuid,
    today: NaiveDate,
) -> AppResult<Option<CodeAgainPlan>> {
    let rows = db
        .query_all_raw(stmt(
            "SELECT problem_slug, box, due, solved_again_on, updated_at FROM practice_reviews \
             WHERE user_id = $1 AND (due <= $2 OR solved_again_on = $2)",
            [user_id.into(), today.into()],
        ))
        .await?;
    let mut scheduled = Vec::with_capacity(rows.len());
    for r in rows {
        let slug: String = r.try_get("", "problem_slug")?;
        // A problem since removed from the curriculum is never offered.
        if curriculum.problem(&slug).is_none() {
            continue;
        }
        scheduled.push(Scheduled {
            slug,
            box_: r.try_get("", "box")?,
            due: r.try_get("", "due")?,
            solved_again_on: r.try_get("", "solved_again_on")?,
            updated_at: r.try_get("", "updated_at")?,
        });
    }
    let Some((row, done)) = choose(&scheduled, today) else { return Ok(None) };
    let Some(problem) = curriculum.problem(&row.slug) else { return Ok(None) };
    let days_since_solved = db
        .query_one_raw(stmt(
            "SELECT ($2::date - max((s.created_at AT TIME ZONE COALESCE(u.timezone, 'UTC'))::date))::int AS days \
             FROM submissions s JOIN users u ON u.id = s.user_id \
             WHERE s.user_id = $1 AND s.target_kind = 'problem' AND s.target_slug = $3 AND s.passed",
            [user_id.into(), today.into(), row.slug.clone().into()],
        ))
        .await?
        .map(|r| r.try_get::<Option<i32>>("", "days"))
        .transpose()?
        .flatten();
    Ok(Some(CodeAgainPlan {
        path: if done { format!("/practice/{}", problem.slug) } else { format!("/practice/{}?again=1", problem.slug) },
        slug: problem.slug.clone(),
        title: problem.title.clone(),
        difficulty: problem.difficulty.clone(),
        days_since_solved,
        due_count: scheduled.iter().filter(|r| r.due <= today).count(),
        done,
        comes_back: done.then_some(row.due),
    }))
}

/// An exercise from an elective track the learner joined.
#[derive(Debug, Serialize)]
pub struct ElectiveCodePlan {
    pub track_slug: String,
    pub track_title: String,
    /// `<lesson slug>#<exercise id>`, as submitted.
    pub slug: String,
    pub title: String,
    pub lesson_slug: String,
    pub lesson_title: String,
    /// The lesson page, at the exercise.
    pub path: String,
    /// The learner submitted an attempt at it today.
    pub attempted: bool,
    /// One of today's attempts passed.
    pub passed: bool,
}

/// A learner's submissions to one exercise.
#[derive(Debug, Clone, Copy, Default)]
struct Attempts {
    passed: bool,
    /// The latest attempt today, and whether any of today's passed.
    today: Option<(DateTime<Utc>, bool)>,
}

/// The exercise a track offers today, with (attempted, passed) for today:
/// the one in this track the learner last submitted today; else the first
/// exercise without a passing attempt in the `studied` lessons (completed
/// or in progress), in the track's order; else the first such exercise of
/// the track's `next` lesson. `lessons` are the track's lessons in order,
/// each with its exercises' slugs.
fn pick_exercise<'a>(
    lessons: &'a [(String, Vec<String>)],
    studied: &HashSet<&str>,
    next: Option<&str>,
    attempts: &HashMap<String, Attempts>,
) -> Option<(&'a str, bool, bool)> {
    let all = lessons.iter().flat_map(|(_, exercises)| exercises);
    let latest_today = all.filter_map(|slug| Some((slug, attempts.get(slug)?.today?))).max_by_key(|(_, (at, _))| *at);
    if let Some((slug, (_, passed))) = latest_today {
        return Some((slug, true, passed));
    }
    let unsolved = |exercises: &'a Vec<String>| {
        exercises.iter().find(|slug| !attempts.get(*slug).is_some_and(|a| a.passed)).map(String::as_str)
    };
    lessons
        .iter()
        .filter(|(lesson, _)| studied.contains(lesson.as_str()))
        .find_map(|(_, exercises)| unsolved(exercises))
        .or_else(|| lessons.iter().find(|(lesson, _)| Some(lesson.as_str()) == next).and_then(|(_, e)| unsolved(e)))
        .map(|slug| (slug, false, false))
}

/// For each elective the learner is enrolled in, in curriculum order, the
/// exercise to code today ([`pick_exercise`]); a track with none is left
/// out.
pub async fn elective_code(
    db: &DatabaseConnection,
    curriculum: &Curriculum,
    user_id: Uuid,
    today: NaiveDate,
    progress: &ProgressSummary,
    electives: &[RoadmapElective],
) -> AppResult<Vec<ElectiveCodePlan>> {
    let enrolled: Vec<&RoadmapElective> = electives.iter().filter(|e| e.enrolled).collect();
    if enrolled.is_empty() {
        return Ok(Vec::new());
    }
    let rows = db
        .query_all_raw(stmt(
            "SELECT target_slug, bool_or(passed) AS passed, max(created_at) FILTER (WHERE day = $2) AS last_today, \
                    coalesce(bool_or(passed) FILTER (WHERE day = $2), false) AS passed_today \
             FROM (SELECT s.target_slug, s.passed, s.created_at, \
                          (s.created_at AT TIME ZONE COALESCE(u.timezone, 'UTC'))::date AS day \
                   FROM submissions s JOIN users u ON u.id = s.user_id \
                   WHERE s.user_id = $1 AND s.target_kind = 'exercise') s \
             GROUP BY target_slug",
            [user_id.into(), today.into()],
        ))
        .await?;
    let mut attempts = HashMap::new();
    for r in rows {
        let last_today: Option<DateTime<Utc>> = r.try_get("", "last_today")?;
        let passed_today: bool = r.try_get("", "passed_today")?;
        attempts.insert(
            r.try_get::<String>("", "target_slug")?,
            Attempts { passed: r.try_get("", "passed")?, today: last_today.map(|at| (at, passed_today)) },
        );
    }
    let studied: HashSet<&str> =
        progress.completed_slugs.iter().chain(&progress.in_progress_slugs).map(String::as_str).collect();
    let mut plans = Vec::new();
    for elective in enrolled {
        let Some(track) = curriculum.tracks.iter().find(|t| t.slug == elective.track_slug) else { continue };
        let lessons: Vec<(String, Vec<String>)> = track
            .modules
            .iter()
            .flat_map(|m| &m.lessons)
            .filter_map(|summary| {
                let lesson = curriculum.lesson(&summary.slug)?;
                let exercises = lesson.exercises.iter().map(|e| format!("{}#{}", summary.slug, e.id)).collect();
                Some((summary.slug.clone(), exercises))
            })
            .collect();
        let next = elective.next_lesson.as_ref().map(|n| n.slug.as_str());
        let Some((slug, attempted, passed)) = pick_exercise(&lessons, &studied, next, &attempts) else { continue };
        let Some((lesson_slug, id)) = slug.split_once('#') else { continue };
        let Some(lesson) = curriculum.lesson(lesson_slug) else { continue };
        let Some(exercise) = lesson.exercises.iter().find(|e| e.id == id) else { continue };
        plans.push(ElectiveCodePlan {
            track_slug: elective.track_slug.clone(),
            track_title: elective.track_title.clone(),
            slug: slug.to_string(),
            title: exercise.title.clone(),
            lesson_slug: lesson_slug.to_string(),
            lesson_title: lesson.summary.title.clone(),
            path: format!("/learn/{lesson_slug}#{}", exercise_anchor(id)),
            attempted,
            passed,
        });
    }
    Ok(plans)
}

/// The id of an exercise's element on its lesson page (`Exercise.tsx`).
pub fn exercise_anchor(id: &str) -> String {
    format!("exercise-{id}")
}

/// A lesson whose review questions the learner keeps missing.
#[derive(Debug, Serialize, PartialEq, Eq)]
pub struct WeakLesson {
    pub slug: String,
    pub title: String,
    /// Misses in all, over the questions counted.
    pub misses: i64,
    /// Questions missed at least once and still in a low box.
    pub questions: i64,
}

/// Up to [`WEAK_LESSONS`] lessons, most misses first, counting the misses of
/// questions still in box [`WEAK_MAX_BOX`] or lower, and only lessons with
/// [`WEAK_MIN_MISSES`] or more.
pub async fn weak(db: &DatabaseConnection, curriculum: &Curriculum, user_id: Uuid) -> AppResult<Vec<WeakLesson>> {
    let rows = db
        .query_all_raw(stmt(
            "SELECT regexp_replace(question, '#[0-9]+$', '') AS lesson, \
                    sum(lapses)::bigint AS misses, count(*)::bigint AS questions \
             FROM review_items WHERE user_id = $1 AND box <= $2 AND lapses > 0 \
             GROUP BY 1 HAVING sum(lapses) >= $3 \
             ORDER BY misses DESC, questions DESC, lesson",
            [user_id.into(), WEAK_MAX_BOX.into(), WEAK_MIN_MISSES.into()],
        ))
        .await?;
    let mut weak = Vec::new();
    for r in rows {
        let slug: String = r.try_get("", "lesson")?;
        let Some(lesson) = curriculum.lesson(&slug) else { continue };
        weak.push(WeakLesson {
            title: lesson.summary.title.clone(),
            slug,
            misses: r.try_get("", "misses")?,
            questions: r.try_get("", "questions")?,
        });
        if weak.len() == WEAK_LESSONS {
            break;
        }
    }
    Ok(weak)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(s: &str) -> NaiveDate {
        NaiveDate::parse_from_str(s, "%Y-%m-%d").unwrap()
    }

    #[test]
    fn the_first_solve_starts_box_one_due_in_three_days() {
        let s = after_pass(None, d("2026-12-19"));
        assert_eq!(s, Schedule { change: Change::Scheduled, box_: 1, due: d("2026-12-22") });
    }

    #[test]
    fn a_due_solve_moves_up_a_box_and_waits_longer() {
        let today = d("2026-12-19");
        let s = after_pass(Some((1, today)), today);
        assert_eq!(s, Schedule { change: Change::Advanced, box_: 2, due: d("2026-12-26") });
        // Overdue counts as due, and the gap runs from today.
        let s = after_pass(Some((2, d("2026-11-01"))), today);
        assert_eq!(s, Schedule { change: Change::Advanced, box_: 3, due: today + Days::new(21) });
        let s = after_pass(Some((4, today)), today);
        assert_eq!((s.box_, s.due), (5, today + Days::new(120)));
    }

    #[test]
    fn the_last_box_is_a_cap() {
        let today = d("2026-12-19");
        let s = after_pass(Some((5, today)), today);
        assert_eq!(s, Schedule { change: Change::Advanced, box_: 5, due: today + Days::new(120) });
    }

    #[test]
    fn solving_early_changes_nothing() {
        let today = d("2026-12-19");
        let s = after_pass(Some((2, d("2026-12-20"))), today);
        assert_eq!(s, Schedule { change: Change::Unchanged, box_: 2, due: d("2026-12-20") });
    }

    #[test]
    fn gaps_grow_and_clamp() {
        let days: Vec<Days> = (0..=6).map(gap).collect();
        let expected = [3, 3, 7, 21, 60, 120, 120].map(Days::new);
        assert_eq!(days, expected);
    }

    fn row(slug: &str, box_: i16, due: &str, again: Option<&str>, at: i64) -> Scheduled {
        Scheduled {
            slug: slug.into(),
            box_,
            due: d(due),
            solved_again_on: again.map(d),
            updated_at: DateTime::from_timestamp(at, 0).unwrap(),
        }
    }

    #[test]
    fn the_most_overdue_problem_comes_first_then_the_lowest_box() {
        let today = d("2026-12-19");
        let rows = [
            row("b", 3, "2026-12-15", None, 0),
            row("a", 2, "2026-12-10", None, 0),
            row("c", 1, "2026-12-10", None, 0),
            row("later", 1, "2026-12-25", None, 0),
        ];
        let (picked, done) = choose(&rows, today).unwrap();
        assert_eq!((picked.slug.as_str(), done), ("c", false));
        assert!(choose(&rows[3..], today).is_none(), "nothing due");
    }

    #[test]
    fn one_solve_again_a_day() {
        let today = d("2026-12-19");
        let rows = [
            row("due", 1, "2026-12-01", None, 0),
            row("done-earlier", 2, "2026-12-26", Some("2026-12-19"), 10),
            row("done-later", 2, "2026-12-26", Some("2026-12-19"), 20),
            row("yesterday", 2, "2026-12-25", Some("2026-12-18"), 30),
        ];
        let (picked, done) = choose(&rows, today).unwrap();
        assert_eq!((picked.slug.as_str(), done), ("done-later", true), "today's, not another due one");
    }

    fn lessons() -> Vec<(String, Vec<String>)> {
        vec![
            ("t/m/one".into(), vec!["t/m/one#a".into(), "t/m/one#b".into()]),
            ("t/m/two".into(), vec![]),
            ("t/m/three".into(), vec!["t/m/three#c".into()]),
        ]
    }

    fn passed(slugs: &[&str]) -> HashMap<String, Attempts> {
        slugs.iter().map(|s| (String::from(*s), Attempts { passed: true, today: None })).collect()
    }

    #[test]
    fn an_elective_offers_the_first_unsolved_exercise_of_a_studied_lesson() {
        let lessons = lessons();
        let studied: HashSet<&str> = ["t/m/one", "t/m/three"].into();
        assert_eq!(pick_exercise(&lessons, &studied, None, &HashMap::new()), Some(("t/m/one#a", false, false)));
        let solved = passed(&["t/m/one#a"]);
        assert_eq!(pick_exercise(&lessons, &studied, None, &solved), Some(("t/m/one#b", false, false)));
        let solved = passed(&["t/m/one#a", "t/m/one#b"]);
        assert_eq!(pick_exercise(&lessons, &studied, None, &solved), Some(("t/m/three#c", false, false)));
    }

    #[test]
    fn with_every_studied_exercise_solved_the_next_lesson_offers_one() {
        let lessons = lessons();
        let studied: HashSet<&str> = ["t/m/one"].into();
        let solved = passed(&["t/m/one#a", "t/m/one#b"]);
        assert_eq!(pick_exercise(&lessons, &studied, Some("t/m/three"), &solved), Some(("t/m/three#c", false, false)));
        assert_eq!(pick_exercise(&lessons, &studied, Some("t/m/two"), &solved), None, "the next lesson has none");
        assert_eq!(pick_exercise(&lessons, &studied, None, &solved), None);
        let solved = passed(&["t/m/one#a", "t/m/one#b", "t/m/three#c"]);
        assert_eq!(pick_exercise(&lessons, &studied, Some("t/m/three"), &solved), None);
    }

    #[test]
    fn todays_latest_attempt_in_the_track_stays_the_days_exercise() {
        let lessons = lessons();
        let studied: HashSet<&str> = ["t/m/one"].into();
        let at = |s: i64| DateTime::from_timestamp(s, 0).unwrap();
        let attempts = HashMap::from([
            ("t/m/one#a".to_string(), Attempts { passed: true, today: Some((at(10), true)) }),
            ("t/m/one#b".to_string(), Attempts { passed: false, today: Some((at(20), false)) }),
            ("elsewhere#x".to_string(), Attempts { passed: false, today: Some((at(30), false)) }),
        ]);
        assert_eq!(pick_exercise(&lessons, &studied, None, &attempts), Some(("t/m/one#b", true, false)));
        let attempts =
            HashMap::from([("t/m/one#a".to_string(), Attempts { passed: true, today: Some((at(10), true)) })]);
        assert_eq!(
            pick_exercise(&lessons, &studied, None, &attempts),
            Some(("t/m/one#a", true, true)),
            "solved today, still shown"
        );
    }
}

//! Learning activity log: one row per (user, local day). Every service that
//! records learning (lesson progress, quiz attempts, submissions) calls
//! [`record`]. Streaks are computed from this table ([`streak`]).
//!
//! A day is the learner's own calendar day, in the IANA time zone stored on
//! their account (UTC when unset). Postgres does the conversion, so the day
//! is computed from the database clock and tz data in one place.
use chrono::{Duration, NaiveDate};
use sea_orm::*;
use serde::Serialize;
use uuid::Uuid;

use crate::error::{AppError, AppResult};

/// The learner's local date, as SQL. `$1` is the user id.
pub(crate) const LOCAL_TODAY: &str = "(now() AT TIME ZONE COALESCE(u.timezone, 'UTC'))::date";

pub async fn record<C: ConnectionTrait>(db: &C, user_id: Uuid) -> AppResult<()> {
    db.execute_raw(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        format!(
            "INSERT INTO activity_days (user_id, day) SELECT u.id, {LOCAL_TODAY} FROM users u WHERE u.id = $1 \
             ON CONFLICT (user_id, day) DO NOTHING"
        ),
        [user_id.into()],
    ))
    .await?;
    Ok(())
}

/// Today's date where the learner is.
pub async fn today<C: ConnectionTrait>(db: &C, user_id: Uuid) -> AppResult<chrono::NaiveDate> {
    db.query_one_raw(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        format!("SELECT {LOCAL_TODAY} AS today FROM users u WHERE u.id = $1"),
        [user_id.into()],
    ))
    .await?
    .ok_or(AppError::NotFound("user"))?
    .try_get::<chrono::NaiveDate>("", "today")
    .map_err(Into::into)
}

/// Whether `name` is a time zone Postgres knows. Checked on write, so the
/// conversions above never meet a name they cannot resolve.
pub async fn is_known_timezone<C: ConnectionTrait>(db: &C, name: &str) -> AppResult<bool> {
    let row = db
        .query_one_raw(Statement::from_sql_and_values(
            DatabaseBackend::Postgres,
            "SELECT EXISTS (SELECT 1 FROM pg_timezone_names WHERE name = $1) AS known",
            [name.into()],
        ))
        .await?;
    Ok(row.map(|r| r.try_get::<bool>("", "known")).transpose()?.unwrap_or(false))
}

/// How far back a streak can reach; activity days are kept this long
/// (`retention`).
pub const LOOKBACK_DAYS: i64 = 400;
/// A missed day is forgiven when the last forgiven one is at least this many
/// days before it: one freeze a week.
const FREEZE_EVERY_DAYS: i64 = 7;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Streak {
    /// Consecutive active days ending today, or yesterday while today is
    /// still open. Forgiven days bridge the run but are not counted.
    pub days: u32,
    /// The longest run in the lookback window.
    pub longest: u32,
    /// Missed days that were forgiven and kept a run going.
    pub frozen: Vec<NaiveDate>,
    /// Whether missing today would be forgiven.
    pub freeze_available: bool,
}

/// The learner's active days in the lookback window.
pub async fn days<C: ConnectionTrait>(db: &C, user_id: Uuid, today: NaiveDate) -> AppResult<Vec<NaiveDate>> {
    let rows = db
        .query_all_raw(Statement::from_sql_and_values(
            DatabaseBackend::Postgres,
            "SELECT day FROM activity_days WHERE user_id = $1 AND day >= $2 ORDER BY day",
            [user_id.into(), (today - Duration::days(LOOKBACK_DAYS)).into()],
        ))
        .await?;
    Ok(rows.iter().map(|r| r.try_get("", "day")).collect::<Result<_, DbErr>>()?)
}

/// The streak from a learner's active days. A single missed day inside a run
/// is forgiven, at most once every [`FREEZE_EVERY_DAYS`] days; a second miss
/// in a row, or one too soon after the last forgiven day, ends the run.
/// Today never counts as missed: the day is not over.
pub fn streak(days: &[NaiveDate], today: NaiveDate) -> Streak {
    let active: std::collections::HashSet<NaiveDate> = days.iter().copied().filter(|d| *d <= today).collect();
    let Some(first) = active.iter().min().copied() else {
        return Streak { freeze_available: false, ..Streak::default() };
    };
    let can_freeze =
        |last: Option<NaiveDate>, day: NaiveDate| last.is_none_or(|f| (day - f).num_days() >= FREEZE_EVERY_DAYS);
    let (mut run, mut longest) = (0u32, 0u32);
    let mut frozen: Vec<NaiveDate> = Vec::new();
    // The freeze in force, and the one before it: a freeze that is followed
    // by another miss saved nothing, so it is handed back.
    let (mut last_freeze, mut before_last): (Option<NaiveDate>, Option<NaiveDate>) = (None, None);
    let mut day = first;
    while day <= today {
        if active.contains(&day) {
            run += 1;
            longest = Ord::max(longest, run);
        } else if day < today {
            if run > 0 && frozen.last() != Some(&(day - Duration::days(1))) && can_freeze(last_freeze, day) {
                before_last = last_freeze;
                last_freeze = Some(day);
                frozen.push(day);
            } else {
                if frozen.last() == Some(&(day - Duration::days(1))) {
                    frozen.pop();
                    last_freeze = before_last;
                }
                run = 0;
            }
        }
        day += Duration::days(1);
    }
    Streak { days: run, longest, frozen, freeze_available: run > 0 && can_freeze(last_freeze, today) }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(s: &str) -> NaiveDate {
        NaiveDate::parse_from_str(s, "%Y-%m-%d").unwrap()
    }

    #[test]
    fn streak_counts_consecutive_days() {
        let today = d("2026-09-26");
        assert_eq!(streak(&[d("2026-09-24"), d("2026-09-25"), d("2026-09-26")], today).days, 3);
        assert_eq!(streak(&[d("2026-09-24"), d("2026-09-25")], today).days, 2, "today is still open");
        assert_eq!(streak(&[d("2026-09-20")], today).days, 0);
        assert_eq!(streak(&[], today), Streak::default());
    }

    #[test]
    fn one_missed_day_a_week_is_forgiven() {
        let today = d("2026-09-26");
        // The 24th was missed.
        let s = streak(&[d("2026-09-22"), d("2026-09-23"), d("2026-09-25"), d("2026-09-26")], today);
        assert_eq!((s.days, s.longest), (4, 4));
        assert_eq!(s.frozen, vec![d("2026-09-24")]);
        assert!(!s.freeze_available, "the week's freeze is spent");

        // Yesterday missed, today still open: the freeze holds the run.
        let s = streak(&[d("2026-09-23"), d("2026-09-24")], today);
        assert_eq!(s.days, 2);
        assert_eq!(s.frozen, vec![d("2026-09-25")]);
    }

    #[test]
    fn two_misses_in_a_row_or_in_a_week_end_the_run() {
        let today = d("2026-09-26");
        // The 23rd and 24th were both missed.
        let s = streak(&[d("2026-09-21"), d("2026-09-22"), d("2026-09-25"), d("2026-09-26")], today);
        assert_eq!((s.days, s.longest), (2, 2));
        assert!(s.frozen.is_empty(), "a freeze that saved nothing is handed back");
        assert!(s.freeze_available);

        // The 21st and the 24th were missed: three days apart.
        let s = streak(
            &[d("2026-09-19"), d("2026-09-20"), d("2026-09-22"), d("2026-09-23"), d("2026-09-25"), d("2026-09-26")],
            today,
        );
        assert_eq!((s.days, s.longest), (2, 4));
        assert_eq!(s.frozen, vec![d("2026-09-21")]);

        // Misses eight days apart are both forgiven.
        let mut days: Vec<NaiveDate> = (10..=26).map(|n| d(&format!("2026-09-{n}"))).collect();
        days.retain(|x| *x != d("2026-09-13") && *x != d("2026-09-21"));
        let s = streak(&days, today);
        assert_eq!(s.days, 15);
        assert_eq!(s.frozen.len(), 2);
    }
}

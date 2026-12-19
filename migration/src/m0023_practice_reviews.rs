//! Solved problems come back, and missed review questions are counted.
//!
//! * `practice_reviews`: one row per (user, problem) the learner has solved,
//!   on a Leitner schedule like `review_items` but with longer gaps (3, 7,
//!   21, 60 and 120 days for boxes 1 to 5; see `services::practice`).
//!   `problem_slug` references content by slug, like progress, so it is not
//!   a foreign key. `box` is the learner's current box (1 to 5), `due` the
//!   local day the problem should be solved again, and `solved_again_on` the
//!   learner's local day of the last solve that moved it up a box (a solve
//!   before it is due changes nothing), so the daily plan knows the day's
//!   "solve again" step is done. Rows go with the account.
//!   Backfilled from `submissions` ([`BACKFILL`]).
//! * `review_items.lapses`: how many times the learner missed the question
//!   (a wrong quiz or review answer, or "missed it" in the audio review). It
//!   only ever grows. Every question starts at 0: misses count from this
//!   migration on. Box 1 is no sign of a miss, because the audio review moves
//!   a question heard for the first time into box 1.
use sea_orm_migration::prelude::*;

/// Puts every (user, problem) with a passing submission on the schedule in
/// box 1, due 3 days after the learner's local date of their latest pass
/// (`users.timezone`, UTC when unset). A schedule that exists is left alone,
/// so this can run again without changing anything.
pub const BACKFILL: &str = "INSERT INTO practice_reviews (user_id, problem_slug, box, due)
    SELECT s.user_id, s.target_slug, 1,
           max((s.created_at AT TIME ZONE COALESCE(u.timezone, 'UTC'))::date) + 3
    FROM submissions s JOIN users u ON u.id = s.user_id
    WHERE s.target_kind = 'problem' AND s.passed
    GROUP BY s.user_id, s.target_slug
    ON CONFLICT (user_id, problem_slug) DO NOTHING";

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, m: &SchemaManager) -> Result<(), DbErr> {
        let db = m.get_connection();
        db.execute_unprepared(
            "CREATE TABLE IF NOT EXISTS practice_reviews (
                user_id uuid NOT NULL REFERENCES users(id) ON DELETE CASCADE,
                problem_slug varchar(200) NOT NULL,
                box smallint NOT NULL DEFAULT 1 CHECK (box BETWEEN 1 AND 5),
                due date NOT NULL,
                solved_again_on date NULL,
                created_at timestamptz NOT NULL DEFAULT now(),
                updated_at timestamptz NOT NULL DEFAULT now(),
                PRIMARY KEY (user_id, problem_slug)
            );
            ALTER TABLE review_items ADD COLUMN IF NOT EXISTS lapses smallint NOT NULL DEFAULT 0;",
        )
        .await?;
        db.execute_unprepared(BACKFILL).await?;
        Ok(())
    }

    async fn down(&self, m: &SchemaManager) -> Result<(), DbErr> {
        m.get_connection()
            .execute_unprepared(
                "DROP TABLE IF EXISTS practice_reviews; ALTER TABLE review_items DROP COLUMN IF EXISTS lapses;",
            )
            .await?;
        Ok(())
    }
}

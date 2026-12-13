//! The daily goal: minutes of study a day, a text review, badges and an
//! optional reminder email.
//!
//! * `users.daily_minutes`: the learner's goal, in minutes of active study a
//!   day. `users.reminder_hour` (0 to 23, their own time zone) is when to
//!   email them if the day's goal is still open; NULL means no reminder.
//!   `users.reminded_on` is the last local day a reminder went out, set
//!   before sending, so two replicas never send the same day twice.
//! * `study_days`: one row per (user, local day) with study on it: minutes
//!   of active study (the browser reports one a minute while a lesson,
//!   problem or review is open and in use), review questions answered,
//!   whether the goal was met, and `introduced`: the ids of the review
//!   questions first asked that day (a JSON array), so the day's caps on
//!   new questions hold however often the review is read. Separate from
//!   `activity_days`, which still decides the streak: time on a page is not
//!   yet a completed step.
//!   Expires with `activity_days` (`services::retention`).
//! * `badges`: milestones a learner has reached and when.
use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, m: &SchemaManager) -> Result<(), DbErr> {
        m.get_connection()
            .execute_unprepared(
                "ALTER TABLE users
                    ADD COLUMN IF NOT EXISTS daily_minutes smallint NOT NULL DEFAULT 15
                        CHECK (daily_minutes BETWEEN 5 AND 240),
                    ADD COLUMN IF NOT EXISTS reminder_hour smallint NULL CHECK (reminder_hour BETWEEN 0 AND 23),
                    ADD COLUMN IF NOT EXISTS reminded_on date NULL;
                -- The hourly reminder round reads only learners who asked for one.
                CREATE INDEX IF NOT EXISTS users_reminder_hour ON users (reminder_hour)
                    WHERE reminder_hour IS NOT NULL;

                CREATE TABLE IF NOT EXISTS study_days (
                    user_id uuid NOT NULL REFERENCES users(id) ON DELETE CASCADE,
                    day date NOT NULL,
                    minutes smallint NOT NULL DEFAULT 0,
                    reviewed smallint NOT NULL DEFAULT 0,
                    goal_met boolean NOT NULL DEFAULT false,
                    introduced jsonb NOT NULL DEFAULT '[]'::jsonb,
                    last_beat_at timestamptz NULL,
                    PRIMARY KEY (user_id, day)
                );
                -- Retention deletes by day across all learners.
                CREATE INDEX IF NOT EXISTS study_days_day ON study_days (day);

                CREATE TABLE IF NOT EXISTS badges (
                    user_id uuid NOT NULL REFERENCES users(id) ON DELETE CASCADE,
                    badge varchar(32) NOT NULL,
                    earned_at timestamptz NOT NULL DEFAULT now(),
                    PRIMARY KEY (user_id, badge)
                );",
            )
            .await?;
        Ok(())
    }

    async fn down(&self, m: &SchemaManager) -> Result<(), DbErr> {
        m.get_connection()
            .execute_unprepared(
                "DROP TABLE IF EXISTS badges; DROP TABLE IF EXISTS study_days; \
                 DROP INDEX IF EXISTS users_reminder_hour; \
                 ALTER TABLE users DROP COLUMN IF EXISTS reminded_on, DROP COLUMN IF EXISTS reminder_hour, \
                 DROP COLUMN IF EXISTS daily_minutes;",
            )
            .await?;
        Ok(())
    }
}

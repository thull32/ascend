//! Elective tracks a learner has enrolled in.
//!
//! `track_enrolments`: one row per learner per elective track (a language
//! track, say). Elective tracks stay out of the default roadmap; enrolling
//! adds a row, leaving deletes it. `track_slug` references content by slug,
//! like progress, so it is not a foreign key. Rows go with the account.
use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, m: &SchemaManager) -> Result<(), DbErr> {
        m.get_connection()
            .execute_unprepared(
                "CREATE TABLE IF NOT EXISTS track_enrolments (
                    user_id uuid NOT NULL REFERENCES users(id) ON DELETE CASCADE,
                    track_slug varchar(160) NOT NULL,
                    enrolled_at timestamptz NOT NULL DEFAULT now(),
                    PRIMARY KEY (user_id, track_slug)
                );",
            )
            .await?;
        Ok(())
    }

    async fn down(&self, m: &SchemaManager) -> Result<(), DbErr> {
        m.get_connection().execute_unprepared("DROP TABLE IF EXISTS track_enrolments;").await?;
        Ok(())
    }
}

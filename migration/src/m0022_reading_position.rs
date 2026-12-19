//! Reading position: how far into a lesson the learner has read, by section.
//!
//! A lesson's sections are its level-2 headings.
//!
//! * `lesson_progress.read_position`: the id of the furthest section heading
//!   the learner has scrolled past, as the lesson page renders it (the
//!   heading ids of `lesson.toc`). NULL until they pass the first one. It
//!   only moves forward, in the lesson's heading order; an id the lesson no
//!   longer has (the content changed) reads as no position.
//! * `lesson_progress.read_position_at`: when the position last moved
//!   forward. An advance counts as a section read only when it comes at
//!   least 20 seconds after the one before it (or after the row was
//!   created, when the lesson was first opened), so scrolling straight to
//!   the end is not reading.
//! * `study_days.sections_read`: the sections the learner reached that day
//!   that counted as read. Expires with the rest of `study_days`
//!   (`services::retention`).
use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, m: &SchemaManager) -> Result<(), DbErr> {
        m.get_connection()
            .execute_unprepared(
                "ALTER TABLE lesson_progress
                    ADD COLUMN IF NOT EXISTS read_position text NULL,
                    ADD COLUMN IF NOT EXISTS read_position_at timestamptz NULL;
                ALTER TABLE study_days
                    ADD COLUMN IF NOT EXISTS sections_read smallint NOT NULL DEFAULT 0;",
            )
            .await?;
        Ok(())
    }

    async fn down(&self, m: &SchemaManager) -> Result<(), DbErr> {
        m.get_connection()
            .execute_unprepared(
                "ALTER TABLE study_days DROP COLUMN IF EXISTS sections_read; \
                 ALTER TABLE lesson_progress DROP COLUMN IF EXISTS read_position_at, \
                 DROP COLUMN IF EXISTS read_position;",
            )
            .await?;
        Ok(())
    }
}

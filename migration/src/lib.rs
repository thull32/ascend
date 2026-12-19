//! Database schema migrations.
//!
//! Conventions (worth copying in your own projects):
//! * One migration per bounded context, applied in order. Migrations are
//!   append-only: never edit a migration that has shipped; add a new one.
//! * Mutable tables have `created_at`/`updated_at` with DB-side defaults (the
//!   `timestamps` helper); append-only tables (sessions, messages, quiz
//!   attempts, submissions) have only `created_at`.
//! * Foreign keys always declare an `ON DELETE` policy. Rows a user owns
//!   privately cascade (deleting a user removes their data). Shared content
//!   (comments) survives as "deleted user" via SET NULL, so other people's
//!   replies are not destroyed (m0007).
//! * Indexes are declared next to the columns they serve, with a comment on
//!   the query pattern that needs them.
pub use sea_orm_migration::prelude::*;

mod m0001_identity;
mod m0002_learning;
mod m0003_ai;
mod m0004_community;
mod m0005_interviews;
mod m0006_ai_usage_cache_tokens;
mod m0007_integrity;
mod m0008_budget_holds;
mod m0009_shared_rate_limits;
mod m0010_login_devices;
mod m0011_user_timezones;
mod m0012_email_tokens;
mod m0013_retention_indexes;
mod m0014_invites;
mod m0015_audio_feeds;
mod m0016_listening;
mod m0017_admin_audit;
mod m0018_reports_invites_digest;
mod m0019_report_submission;
mod m0020_daily_learning;
mod m0021_track_enrolments;
mod m0022_reading_position;
mod m0023_practice_reviews;
mod m0024_push_subscriptions;

/// The practice schedule's backfill, run by m0023; public so a test can run
/// it inside a transaction it rolls back.
pub use m0023_practice_reviews::BACKFILL as PRACTICE_BACKFILL;

pub struct Migrator;

#[async_trait::async_trait]
impl MigratorTrait for Migrator {
    fn migrations() -> Vec<Box<dyn MigrationTrait>> {
        vec![
            Box::new(m0001_identity::Migration),
            Box::new(m0002_learning::Migration),
            Box::new(m0003_ai::Migration),
            Box::new(m0004_community::Migration),
            Box::new(m0005_interviews::Migration),
            Box::new(m0006_ai_usage_cache_tokens::Migration),
            Box::new(m0007_integrity::Migration),
            Box::new(m0008_budget_holds::Migration),
            Box::new(m0009_shared_rate_limits::Migration),
            Box::new(m0010_login_devices::Migration),
            Box::new(m0011_user_timezones::Migration),
            Box::new(m0012_email_tokens::Migration),
            Box::new(m0013_retention_indexes::Migration),
            Box::new(m0014_invites::Migration),
            Box::new(m0015_audio_feeds::Migration),
            Box::new(m0016_listening::Migration),
            Box::new(m0017_admin_audit::Migration),
            Box::new(m0018_reports_invites_digest::Migration),
            Box::new(m0019_report_submission::Migration),
            Box::new(m0020_daily_learning::Migration),
            Box::new(m0021_track_enrolments::Migration),
            Box::new(m0022_reading_position::Migration),
            Box::new(m0023_practice_reviews::Migration),
            Box::new(m0024_push_subscriptions::Migration),
        ]
    }
}

/// Shared column helpers so every table gets identical timestamp semantics.
pub(crate) fn timestamps(table: &mut TableCreateStatement) -> &mut TableCreateStatement {
    table
        .col(ColumnDef::new(Common::CreatedAt).timestamp_with_time_zone().not_null().default(Expr::current_timestamp()))
        .col(ColumnDef::new(Common::UpdatedAt).timestamp_with_time_zone().not_null().default(Expr::current_timestamp()))
}

#[derive(DeriveIden)]
pub(crate) enum Common {
    CreatedAt,
    UpdatedAt,
}

//! Push subscriptions: the devices where a learner turned on notifications,
//! the second channel for the daily reminder (email is the first).
//!
//! * `push_subscriptions`: one row per browser subscription. `endpoint` is
//!   the URL the browser's push service gave it (unique: a device belongs to
//!   whoever subscribed on it last), `p256dh` and `auth` are the keys the
//!   message is encrypted to (base64url, as the browser sends them).
//!   `last_success_at` is when a push service last accepted a message for it.
//!   A row goes when the learner turns notifications off on that device, when
//!   the push service answers 404 or 410, or with the account (cascade).
//!   At most 10 per learner (`services::push`).
use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, m: &SchemaManager) -> Result<(), DbErr> {
        m.get_connection()
            .execute_unprepared(
                "CREATE TABLE IF NOT EXISTS push_subscriptions (
                    id uuid PRIMARY KEY,
                    user_id uuid NOT NULL REFERENCES users(id) ON DELETE CASCADE,
                    endpoint text NOT NULL UNIQUE,
                    p256dh text NOT NULL,
                    auth text NOT NULL,
                    created_at timestamptz NOT NULL DEFAULT now(),
                    last_success_at timestamptz NULL
                );
                -- The reminder round and the profile read a learner's devices.
                CREATE INDEX IF NOT EXISTS push_subscriptions_user ON push_subscriptions (user_id);",
            )
            .await?;
        Ok(())
    }

    async fn down(&self, m: &SchemaManager) -> Result<(), DbErr> {
        m.get_connection().execute_unprepared("DROP TABLE IF EXISTS push_subscriptions;").await?;
        Ok(())
    }
}

//! Enrolment in elective tracks.
//!
//! An elective track (`elective: true` in its `track.md`, a language track
//! for instance) is browsable by everyone but stays out of the default
//! roadmap. A learner enrols to get it listed with its next lesson on their
//! roadmap, and can leave again; both are idempotent. Enrolment is a row in
//! `track_enrolments` (m0021), keyed by track slug like progress, and
//! cascades with the account.
use std::collections::HashSet;
use std::sync::Arc;

use chrono::Utc;
use sea_orm::sea_query::OnConflict;
use sea_orm::*;
use uuid::Uuid;

use crate::content::Curriculum;
use crate::entities::prelude::*;
use crate::entities::track_enrolments;
use crate::error::{AppError, AppResult};

#[derive(Clone)]
pub struct ElectiveService {
    db: DatabaseConnection,
    curriculum: Arc<Curriculum>,
}

impl ElectiveService {
    pub fn new(db: DatabaseConnection, curriculum: Arc<Curriculum>) -> Self {
        Self { db, curriculum }
    }

    /// Enrols the learner in an elective track, or takes them out of it.
    /// Repeating either is a no-op. A track that does not exist, or is part
    /// of the core curriculum, is `NotFound`: there is no elective by that
    /// name to join.
    pub async fn set_enrolled(&self, user_id: Uuid, track_slug: &str, enrolled: bool) -> AppResult<()> {
        if self.curriculum.elective(track_slug).is_none() {
            return Err(AppError::NotFound("elective track"));
        }
        if enrolled {
            TrackEnrolments::insert(track_enrolments::ActiveModel {
                user_id: Set(user_id),
                track_slug: Set(track_slug.to_string()),
                enrolled_at: Set(Utc::now()),
            })
            // Enrolling twice keeps the first enrolment date.
            .on_conflict(
                OnConflict::columns([track_enrolments::Column::UserId, track_enrolments::Column::TrackSlug])
                    .do_nothing()
                    .to_owned(),
            )
            .exec_without_returning(&self.db)
            .await?;
        } else {
            TrackEnrolments::delete_many()
                .filter(track_enrolments::Column::UserId.eq(user_id))
                .filter(track_enrolments::Column::TrackSlug.eq(track_slug))
                .exec(&self.db)
                .await?;
        }
        Ok(())
    }

    /// The slugs of the elective tracks the learner is enrolled in. A row for
    /// a track that has since left the curriculum, or stopped being elective,
    /// is not reported.
    pub async fn enrolled(&self, user_id: Uuid) -> AppResult<HashSet<String>> {
        let slugs: Vec<String> = TrackEnrolments::find()
            .select_only()
            .column(track_enrolments::Column::TrackSlug)
            .filter(track_enrolments::Column::UserId.eq(user_id))
            .into_tuple()
            .all(&self.db)
            .await?;
        Ok(slugs.into_iter().filter(|s| self.curriculum.elective(s).is_some()).collect())
    }
}

use std::sync::{Arc, Mutex};

use axum::extract::State;
use axum::http::StatusCode;
use axum::routing::get;
use axum::{Json, Router};
use serde::{Deserialize, Deserializer, Serialize};

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Profile {
    pub display_name: String,
    pub bio: Option<String>,
    /// Local hour (0 to 23) for the daily reminder; `None` means no reminder.
    pub reminder_hour: Option<u8>,
}

/// `PATCH /profile`: a field left out stays as it is; a field sent as `null`
/// is cleared (only `bio` and `reminder_hour` can be); a value replaces it.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProfilePatch {
    #[serde(default, deserialize_with = "present")]
    pub display_name: Option<Option<String>>,
    #[serde(default, deserialize_with = "present")]
    pub bio: Option<Option<String>>,
    #[serde(default, deserialize_with = "present")]
    pub reminder_hour: Option<Option<u8>>,
}

/// `None` when the field is absent (with `#[serde(default)]`), `Some(None)`
/// when it is `null`, `Some(Some(v))` when it has a value.
fn present<'de, T, D>(d: D) -> Result<Option<Option<T>>, D::Error>
where
    T: Deserialize<'de>,
    D: Deserializer<'de>,
{
    Option::<T>::deserialize(d).map(Some)
}

type Shared = Arc<Mutex<Profile>>;

async fn get_profile(State(profile): State<Shared>) -> Json<Profile> {
    Json(profile.lock().unwrap().clone())
}

async fn patch_profile(
    State(profile): State<Shared>,
    Json(patch): Json<ProfilePatch>,
) -> Result<Json<Profile>, (StatusCode, String)> {
    let mut profile = profile.lock().unwrap();
    if let Some(Some(hour)) = patch.reminder_hour
        && hour > 23
    {
        let msg = format!("reminder_hour must be 0 to 23, got {hour}");
        return Err((StatusCode::UNPROCESSABLE_ENTITY, msg));
    }
    let display_name = match patch.display_name {
        Some(None) => {
            let msg = "display_name cannot be null".to_owned();
            return Err((StatusCode::UNPROCESSABLE_ENTITY, msg));
        }
        Some(Some(name)) => Some(name),
        None => None,
    };
    if let Some(name) = display_name {
        profile.display_name = name;
    }
    if let Some(bio) = patch.bio {
        profile.bio = bio;
    }
    if let Some(hour) = patch.reminder_hour {
        profile.reminder_hour = hour;
    }
    Ok(Json(profile.clone()))
}

pub fn app(initial: Profile) -> Router {
    Router::new()
        .route("/profile", get(get_profile).patch(patch_profile))
        .with_state(Arc::new(Mutex::new(initial)))
}

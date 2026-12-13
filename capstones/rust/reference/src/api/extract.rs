//! Extractors that check requests in the spec's order and answer in its
//! error format: 415, then 413, then 400, then 404.

use axum::body::Bytes;
use axum::extract::{FromRequest, FromRequestParts, Path, Request};
use axum::http::header::CONTENT_TYPE;
use axum::http::request::Parts;
use axum::http::{HeaderMap, StatusCode};
use serde::de::DeserializeOwned;

use super::error::ApiError;
use crate::Error;
use crate::job::JobId;

/// A JSON request body, decoded into `T`, and the bytes it came from.
///
/// Unlike `axum::Json`, it accepts only `application/json` (not `+json`
/// types), it insists on an object, and every rejection is an [`ApiError`]
/// whose message names the member at fault.
pub(super) struct JsonBody<T> {
    pub(super) value: T,
    /// The body exactly as sent: idempotency fingerprints hash it.
    pub(super) bytes: Bytes,
}

impl<S, T> FromRequest<S> for JsonBody<T>
where
    S: Send + Sync,
    T: DeserializeOwned,
{
    type Rejection = ApiError;

    async fn from_request(req: Request, state: &S) -> Result<Self, ApiError> {
        if !declares_json(req.headers()) {
            return Err(ApiError::UnsupportedMediaType);
        }
        // `Bytes` honours the router's `DefaultBodyLimit`, and says 413 when
        // the body is over it.
        let bytes = Bytes::from_request(req, state).await.map_err(|rejection| {
            if rejection.status() == StatusCode::PAYLOAD_TOO_LARGE {
                ApiError::PayloadTooLarge
            } else {
                ApiError::Job(Error::invalid("body", rejection.body_text()))
            }
        })?;
        let value = decode(&bytes)?;
        Ok(JsonBody { value, bytes })
    }
}

/// Whether the request says its body is `application/json`, with any
/// parameters, in any case.
fn declares_json(headers: &HeaderMap) -> bool {
    headers
        .get(CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.split(';').next())
        .is_some_and(|essence| essence.trim().eq_ignore_ascii_case("application/json"))
}

/// Decodes a body that must be a single JSON object. Errors name the member
/// at fault (`max_attempts: must be from 1 to 20, not 0`), which `serde_json`
/// alone does not do: `serde_path_to_error` tracks where decoding was.
fn decode<T: DeserializeOwned>(body: &[u8]) -> Result<T, Error> {
    // serde reads a struct from a JSON array too, by position, so check
    // that the body is an object before decoding it.
    if body.trim_ascii_start().first() != Some(&b'{') {
        return Err(Error::invalid("body", "must be a JSON object"));
    }
    let mut json = serde_json::Deserializer::from_slice(body);
    let value = serde_path_to_error::deserialize(&mut json).map_err(|e| {
        let path = e.path().to_string();
        match path.as_str() {
            "." => Error::invalid("body", e.into_inner()),
            _ => Error::invalid(path, e.into_inner()),
        }
    })?;
    // Like `serde_json::from_slice`: nothing but whitespace may follow.
    json.end().map_err(|e| Error::invalid("body", e))?;
    Ok(value)
}

/// The `{id}` of a job's path, parsed when the handler asks for it rather
/// than as the request is extracted. The spec reports a bad body (400)
/// before an unknown job (404), and extractors run before the handler reads
/// the body, so the handler decides when to look.
pub(super) struct JobPath(String);

impl<S: Send + Sync> FromRequestParts<S> for JobPath {
    type Rejection = std::convert::Infallible;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        // A segment that cannot be decoded names no job, like one that is
        // not a UUID: the empty string stands for it.
        let raw = Path::<String>::from_request_parts(parts, state)
            .await
            .map(|Path(raw)| raw)
            .unwrap_or_default();
        Ok(JobPath(raw))
    }
}

impl JobPath {
    /// The job's id. An id that is not a UUID names no job: 404, not 400.
    pub(super) fn id(&self) -> Result<JobId, ApiError> {
        self.0
            .parse()
            .map_err(|_| ApiError::NoSuchJob(self.0.clone()))
    }
}

#[cfg(test)]
mod tests {
    use axum::http::HeaderValue;
    use serde::Deserialize;

    use super::*;
    use crate::rules::Priority;

    #[derive(Debug, Deserialize)]
    #[serde(deny_unknown_fields)]
    #[allow(dead_code)] // the fields are read through Debug only
    struct Body {
        name: String,
        priority: Option<Priority>,
    }

    fn message(body: &str) -> String {
        decode::<Body>(body.as_bytes()).unwrap_err().to_string()
    }

    #[test]
    fn content_types() {
        let declared = |value: &str| {
            let mut headers = HeaderMap::new();
            headers.insert(CONTENT_TYPE, HeaderValue::from_str(value).unwrap());
            declares_json(&headers)
        };
        assert!(declared("application/json"));
        assert!(declared("Application/JSON; charset=utf-8"));
        assert!(!declared("application/jsonx"));
        assert!(!declared("text/plain"));
        assert!(!declared("application/problem+json"));
        assert!(!declares_json(&HeaderMap::new()), "no Content-Type at all");
    }

    #[test]
    fn errors_name_the_member_at_fault() {
        assert!(
            message(r#"{"name": "a", "priority": 101}"#)
                .starts_with("priority: must be from -100 to 100")
        );
        assert!(message(r#"{"name": 7}"#).starts_with("name: invalid type: integer `7`"));
        assert!(message(r#"{"priority": 1}"#).starts_with("body: missing field `name`"));
        assert!(message(r#"{"name": "a", "colour": "red"}"#).contains("unknown field `colour`"));
    }

    #[test]
    fn only_a_single_object_is_a_body() {
        for bad in [
            "",
            "null",
            "[]",
            r#"[{"name": "a"}]"#,
            r#"{"name": "a"} {}"#,
            r#"{"name": "a"}}"#,
        ] {
            assert!(decode::<Body>(bad.as_bytes()).is_err(), "{bad:?}");
        }
        assert!(
            decode::<Body>(b" \n{\"name\": \"a\"}\n ").is_ok(),
            "whitespace around it is fine"
        );
    }
}

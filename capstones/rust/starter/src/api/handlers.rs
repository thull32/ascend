//! One handler per endpoint, and the JSON shapes they read and write.
//!
//! Milestone 2. Write a handler for each endpoint of SPEC.md, generic over
//! the store (`async fn get_job<S: Store>(State(app): State<Arc<App<S>>>, ...)`),
//! returning `Result<Response, ApiError>`. For each body, a struct with
//! `#[serde(deny_unknown_fields)]` whose fields are the validated types of
//! `crate::rules`, so that decoding is validating; `Option` for the optional
//! members. Read the body before the path's job id: the spec reports a bad
//! body (400) before an unknown job (404).
//!
//! A job's JSON has all 14 members, `null` where they do not apply, and
//! times in RFC 3339 UTC (`time::serde::rfc3339`); a struct that borrows from
//! the `Job` and derives `Serialize` is one way to write it.

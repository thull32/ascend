#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Decision {
    Retry,
    GiveUp,
}

/// One row of the table: a failed attempt, and what the client should do
/// next.
#[derive(Debug, Clone, Copy)]
pub struct Case {
    pub name: &'static str,
    /// The HTTP status the attempt got.
    pub status: u16,
    /// Which attempt that was, counting from 1.
    pub attempt: u32,
    /// Whether the request is safe to repeat (GET, PUT, or a POST with an
    /// idempotency key).
    pub idempotent: bool,
    pub expected: Decision,
}

const fn case(
    name: &'static str,
    status: u16,
    attempt: u32,
    idempotent: bool,
    expected: Decision,
) -> Case {
    Case {
        name,
        status,
        attempt,
        idempotent,
        expected,
    }
}

/// The cases the retry policy's implementations are tested against.
pub fn cases() -> Vec<Case> {
    use Decision::{GiveUp, Retry};
    vec![
        case("a busy server is retried", 503, 1, false, Retry),
        case("a rate limit is retried", 429, 1, false, Retry),
        case("an idempotent 500 is retried", 500, 1, true, Retry),
        case("an idempotent 504 is retried", 504, 2, true, Retry),
        case("a non-idempotent 500 is final", 500, 1, false, GiveUp),
        case("a 501 is final even when idempotent", 501, 1, true, GiveUp),
        case("a 404 is final even when idempotent", 404, 1, true, GiveUp),
        case("a success is final", 200, 1, true, GiveUp),
        case("the third attempt is the last", 503, 3, true, GiveUp),
    ]
}

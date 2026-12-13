use tracing::instrument;

/// Stands in for the database lookup and the password hash check.
fn verify(email: &str, password: &str) -> Result<u64, String> {
    match (email, password) {
        ("ada@example.com", "correct horse battery") => Ok(7),
        _ => Err("wrong password".to_string()),
    }
}

#[instrument]
async fn login(email: &str, password: &str, remember_me: bool) -> Result<u64, String> {
    tracing::info!("checking credentials");
    verify(email, password)
}

#[instrument(skip(email, password), fields(user_id = tracing::field::Empty), err)]
async fn login_reviewed(email: &str, password: &str, remember_me: bool) -> Result<u64, String> {
    let user_id = verify(email, password)?;
    tracing::Span::current().record("user_id", user_id);
    tracing::info!("signed in");
    Ok(user_id)
}

#[tokio::main]
async fn main() {
    tracing_subscriber::fmt()
        .without_time()
        .with_target(false)
        .with_ansi(false)
        .init();
    let _ = login("ada@example.com", "correct horse battery", true).await;
    let _ = login_reviewed("ada@example.com", "correct horse battery", true).await;
    let _ = login_reviewed("ada@example.com", "tr0ub4dor", false).await;
}

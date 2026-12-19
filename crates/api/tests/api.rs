//! End-to-end API tests against a real Postgres, driving the production
//! router in-process with `tower::ServiceExt::oneshot`.
//!
//! Requires `TEST_DATABASE_URL` (CI provides a Postgres service). When it is
//! unset the tests print a notice and pass, so `cargo test` works offline;
//! when `CI` is set they fail instead, so CI can never pass by skipping.
//! Every test registers its own uniquely named user, so tests can share one
//! database and run in parallel.
use std::sync::Arc;
use std::time::Duration;

use ascend_api::{app, state};
use ascend_core::config::{AiConfig, Config, Environment};
use ascend_core::content::{ContentSource, load_curriculum};
use axum::Router;
use axum::body::Body;
use http::{Request, StatusCode, header};
use http_body_util::BodyExt;
use sea_orm::{ConnectionTrait, DatabaseConnection, Statement};
use sea_orm_migration::MigratorTrait;
use secrecy::SecretString;
use serde_json::{Value, json};
use tower::ServiceExt;

static MIGRATED: tokio::sync::OnceCell<()> = tokio::sync::OnceCell::const_new();

struct TestApp {
    router: Router,
    db: DatabaseConnection,
    state: state::AppState,
    /// Each test app is a distinct client address: the per-IP limits are
    /// shared through Postgres, and parallel tests must not share one.
    client_ip: String,
    /// Every email the app sent.
    emails: Arc<std::sync::Mutex<Vec<ascend_core::email::Email>>>,
}

fn config(url: &str) -> Config {
    Config {
        bind_addr: "127.0.0.1:0".into(),
        database_url: SecretString::from(url.to_string()),
        database_pool_max: 20,
        public_origin: "http://localhost:8080".into(),
        redirect_hosts: vec!["old.example.test".into()],
        signups: ascend_core::config::Signups::Open,
        admin_token: Some(SecretString::from("an-admin-token-that-is-long-enough-123")),
        audio: None,
        cookie_secure: false,
        session_ttl: Duration::from_secs(3600),
        session_idle: Duration::from_secs(1800),
        ai: AiConfig {
            api_key: None,
            model: "test-model".into(),
            base_url: "http://127.0.0.1:9".into(),
            daily_output_token_budget: 1000,
            daily_input_token_budget: 100_000,
            daily_request_budget: 10,
            request_timeout: Duration::from_secs(5),
        },
        log_json: false,
        env: Environment::Development,
        client_ip_header: Some("x-test-client-ip".into()),
        grader_dir: grader_dir(),
        grader_slots: None,
        builder: Default::default(),
        grader_url: None,
        grader_token: None,
        pwned_passwords_url: None,
        email: ascend_core::config::EmailConfig { resend_api_key: None, from: None, base_url: None },
        contact_email: None,
        push: None,
    }
}

fn grader_dir() -> std::path::PathBuf {
    std::env::var("GRADER_DIR")
        .map(Into::into)
        .unwrap_or_else(|_| std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../runtimes/grader"))
}

/// One grader for every test: compiling the runtimes takes a second.
/// Absent runtimes skip the grading tests locally; CI sets GRADER_REQUIRED.
fn grader() -> Option<ascend_grader::Grader> {
    static GRADER: std::sync::OnceLock<Option<ascend_grader::Grader>> = std::sync::OnceLock::new();
    GRADER
        .get_or_init(|| match ascend_grader::Grader::load(&grader_dir(), ascend_grader::Options::default()) {
            Ok(g) => Some(g),
            Err(e) if std::env::var_os("GRADER_REQUIRED").is_none() => {
                eprintln!("grader unavailable ({e}); grading tests skip");
                None
            }
            Err(e) => panic!("{e}"),
        })
        .clone()
}

async fn test_app() -> Option<TestApp> {
    test_app_with(|_| {}).await
}

async fn test_app_with(customise: impl FnOnce(&mut Config)) -> Option<TestApp> {
    let Ok(url) = std::env::var("TEST_DATABASE_URL") else {
        // Offline developer runs may skip; CI must never pass by skipping.
        assert!(std::env::var_os("CI").is_none(), "TEST_DATABASE_URL must be set in CI");
        eprintln!("TEST_DATABASE_URL not set; skipping API integration test");
        return None;
    };
    let mut cfg = config(&url);
    customise(&mut cfg);
    MIGRATED
        .get_or_init(|| async {
            let db = state::connect_db(&cfg).await.expect("connect");
            migration::Migrator::up(&db, None).await.expect("migrate");
        })
        .await;
    let db = state::connect_db(&cfg).await.expect("connect");
    let fixtures = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/content");
    let curriculum = load_curriculum(&ContentSource::Disk(fixtures)).expect("fixture content loads");
    let mut st = state::AppState::build(
        Arc::new(cfg),
        db.clone(),
        curriculum,
        grader().map(ascend_core::services::grading::GradingBackend::Local),
    )
    .expect("state");
    let emails = Arc::new(std::sync::Mutex::new(Vec::new()));
    st.mailer = ascend_core::email::Mailer::Memory(emails.clone());
    let id = uuid::Uuid::now_v7().as_u128();
    let client_ip = format!("fd00::{:x}:{:x}", (id >> 16) & 0xffff, id & 0xffff);
    Some(TestApp { router: app::build(st.clone()), db, state: st, client_ip, emails })
}

struct Res {
    status: StatusCode,
    headers: http::HeaderMap,
    body: Value,
}

impl TestApp {
    async fn call(&self, method: &str, path: &str, body: Option<Value>, cookie: Option<&str>, csrf: bool) -> Res {
        let mut req = Request::builder().method(method).uri(path).header("x-test-client-ip", &self.client_ip);
        if csrf {
            req = req.header("x-requested-with", "fetch");
        }
        if let Some(c) = cookie {
            req = req.header(header::COOKIE, c);
        }
        let req = match body {
            Some(b) => req.header(header::CONTENT_TYPE, "application/json").body(Body::from(b.to_string())),
            None => req.body(Body::empty()),
        }
        .unwrap();
        let res = self.router.clone().oneshot(req).await.unwrap();
        let status = res.status();
        let headers = res.headers().clone();
        let bytes = res.into_body().collect().await.unwrap().to_bytes();
        let body = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
        Res { status, headers, body }
    }

    async fn register(&self) -> (String, Value) {
        let email = format!("t-{}@example.com", uuid::Uuid::now_v7());
        let r = self
            .call(
                "POST",
                "/api/auth/register",
                Some(json!({"email": email, "password": "correct-horse-battery", "display_name": "Tester"})),
                None,
                true,
            )
            .await;
        assert_eq!(r.status, StatusCode::OK, "register: {:?}", r.body);
        let set_cookie = r
            .headers
            .get_all(header::SET_COOKIE)
            .iter()
            .filter_map(|v| v.to_str().ok())
            .find(|v| v.starts_with("ascend_session="))
            .expect("session cookie");
        assert!(set_cookie.contains("HttpOnly"), "cookie must be HttpOnly");
        assert!(set_cookie.contains("SameSite=Lax"), "cookie must be SameSite=Lax");
        let cookie = set_cookie.split(';').next().unwrap().to_string();
        (cookie, r.body)
    }
}

#[tokio::test]
async fn health_and_security_headers() {
    let Some(app) = test_app().await else { return };
    let r = app.call("GET", "/api/readyz", None, None, false).await;
    assert_eq!(r.status, StatusCode::OK);
    assert_eq!(r.body["database"], true);
    assert_eq!(r.body["ai"], false);
    for h in [
        "content-security-policy",
        "x-frame-options",
        "x-content-type-options",
        "strict-transport-security",
        "x-request-id",
    ] {
        assert!(r.headers.contains_key(h), "missing header {h}");
    }
    let r = app.call("GET", "/api/nope", None, None, false).await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);
    assert_eq!(r.body["code"], "not_found");
}

#[tokio::test]
async fn auth_lifecycle_and_session_storage() {
    let Some(app) = test_app().await else { return };
    let (cookie, user) = app.register().await;
    assert!(user.get("password_hash").is_none(), "hash must never be serialised");

    let me = app.call("GET", "/api/auth/me", None, Some(&cookie), false).await;
    assert_eq!(me.status, StatusCode::OK);
    assert_eq!(me.body["email"], user["email"]);

    // The raw token must not be stored: only its SHA-256.
    let token = cookie.split_once('=').unwrap().1.to_string();
    let rows = app
        .db
        .query_all_raw(Statement::from_sql_and_values(
            sea_orm::DatabaseBackend::Postgres,
            "SELECT count(*)::bigint AS n FROM sessions WHERE token_hash = $1",
            [token.clone().into()],
        ))
        .await
        .unwrap();
    let n: i64 = rows[0].try_get("", "n").unwrap();
    assert_eq!(n, 0, "raw session token found in the database");

    let out = app.call("POST", "/api/auth/logout", Some(json!({})), Some(&cookie), true).await;
    assert_eq!(out.status, StatusCode::OK);
    let me = app.call("GET", "/api/auth/me", None, Some(&cookie), false).await;
    assert_eq!(me.status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn login_errors_do_not_leak_account_existence() {
    let Some(app) = test_app().await else { return };
    let (_, user) = app.register().await;
    let email = user["email"].as_str().unwrap();
    let wrong_pw = app
        .call("POST", "/api/auth/login", Some(json!({"email": email, "password": "wrong-password-123"})), None, true)
        .await;
    let no_user = app
        .call(
            "POST",
            "/api/auth/login",
            Some(json!({"email": "nobody-xyz@example.com", "password": "wrong-password-123"})),
            None,
            true,
        )
        .await;
    assert_eq!(wrong_pw.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(wrong_pw.body, no_user.body, "responses must be identical");

    let dup = app
        .call(
            "POST",
            "/api/auth/register",
            Some(json!({"email": email, "password": "correct-horse-battery", "display_name": "Dup"})),
            None,
            true,
        )
        .await;
    assert_eq!(dup.status, StatusCode::CONFLICT);

    let weak = app
        .call(
            "POST",
            "/api/auth/register",
            Some(json!({"email": "weak@example.com", "password": "short", "display_name": "W"})),
            None,
            true,
        )
        .await;
    assert_eq!(weak.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(weak.body["message"].as_str().unwrap().contains("password"));
    // 14 characters: one short of NIST's minimum for a single factor.
    let body = json!({"email": "fourteen@example.com", "password": "fourteen-chars", "display_name": "W"});
    let short = app.call("POST", "/api/auth/register", Some(body), None, true).await;
    assert_eq!(short.status, StatusCode::UNPROCESSABLE_ENTITY);
}

/// A stand-in for the Pwned Passwords range API that lists one password.
async fn stub_pwned_passwords(breached: &'static str) -> String {
    use sha1::{Digest, Sha1};
    let hash: String = Sha1::digest(breached.as_bytes()).iter().map(|b| format!("{b:02X}")).collect();
    let router = axum::Router::new().route(
        "/range/{prefix}",
        axum::routing::get(move |axum::extract::Path(prefix): axum::extract::Path<String>| {
            let hash = hash.clone();
            async move {
                // Padding (count 0) the way the real service adds it.
                let mut body = String::from("0000000000000000000000000000000000A:0\r\n");
                if hash.starts_with(&prefix) {
                    body.push_str(&format!("{}:42\r\n", &hash[5..]));
                }
                body
            }
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    format!("http://{addr}")
}

#[tokio::test]
async fn breached_passwords_are_refused_at_sign_up_and_an_outage_does_not_block_it() {
    use ascend_core::auth::breached::BreachedPasswords;
    use ascend_core::auth::service::{AuthService, RegisterInput};
    let Some(app) = test_app().await else { return };
    let url = stub_pwned_passwords("a-breached-passphrase-123").await;
    let auth = AuthService::new(app.db.clone(), Duration::from_secs(3600), Duration::from_secs(1800))
        .with_breach_check(BreachedPasswords::new(url).unwrap());
    let input = |password: &str| RegisterInput {
        email: format!("t-{}@example.com", uuid::Uuid::now_v7()),
        password: password.into(),
        display_name: "T".into(),
        timezone: None,
        invite: None,
    };
    match auth.register(input("a-breached-passphrase-123"), None).await {
        Err(ascend_core::AppError::Validation(m)) => assert!(m.contains("data breach"), "{m}"),
        Err(e) => panic!("expected a validation error, got {e:?}"),
        Ok(_) => panic!("a breached password was accepted"),
    }
    assert!(auth.register(input("an-unbreached-passphrase-456"), None).await.is_ok());

    // Nothing listening: the check fails open.
    let down = AuthService::new(app.db.clone(), Duration::from_secs(3600), Duration::from_secs(1800))
        .with_breach_check(BreachedPasswords::new("http://127.0.0.1:9").unwrap());
    assert!(down.register(input("a-breached-passphrase-123"), None).await.is_ok());
}

impl TestApp {
    /// Waits for the background task to send an email to `to` whose subject
    /// contains `subject`, and returns the token in its link.
    async fn link_token(&self, to: &str, subject: &str) -> String {
        for _ in 0..100 {
            let found =
                self.emails.lock().unwrap().iter().rev().find(|e| e.to == to && e.subject.contains(subject)).cloned();
            if let Some(e) = found {
                let at = e.text.find("#token=").expect("link with a token");
                return e.text[at + 7..].split_whitespace().next().unwrap().to_string();
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        panic!("no '{subject}' email to {to}");
    }
}

fn session_from(r: &Res) -> String {
    r.headers
        .get_all(header::SET_COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .find(|v| v.starts_with("ascend_session="))
        .map(|v| v.split(';').next().unwrap().to_string())
        .expect("session cookie")
}

#[tokio::test]
async fn a_forgotten_password_is_reset_by_email_and_signs_out_everywhere() {
    let Some(app) = test_app().await else { return };
    let (old_session, me) = app.register().await;
    let email = me["email"].as_str().unwrap().to_string();

    let r =
        app.call("POST", "/api/auth/password/forgot", Some(json!({"email": email.to_uppercase()})), None, true).await;
    assert_eq!(r.status, StatusCode::OK, "{:?}", r.body);
    let token = app.link_token(&email, "Reset").await;

    // A weak password is refused without spending the link.
    let weak = app
        .call("POST", "/api/auth/password/reset", Some(json!({"token": token, "password": "short"})), None, true)
        .await;
    assert_eq!(weak.status, StatusCode::UNPROCESSABLE_ENTITY);

    let body = json!({"token": token, "password": "a-brand-new-passphrase"});
    let reset = app.call("POST", "/api/auth/password/reset", Some(body.clone()), None, true).await;
    assert_eq!(reset.status, StatusCode::OK, "{:?}", reset.body);
    assert_eq!(reset.body["email_verified"], true, "following the link proves the address");
    let new_session = session_from(&reset);
    assert_eq!(app.call("GET", "/api/auth/me", None, Some(&new_session), false).await.status, StatusCode::OK);
    assert_eq!(
        app.call("GET", "/api/auth/me", None, Some(&old_session), false).await.status,
        StatusCode::UNAUTHORIZED,
        "every other session is signed out"
    );
    // The link works once.
    let again = app.call("POST", "/api/auth/password/reset", Some(body), None, true).await;
    assert_eq!(again.status, StatusCode::UNPROCESSABLE_ENTITY);
    // The new password signs in; the old one does not.
    let login = |password: &str| json!({"email": email, "password": password});
    let ok = app.call("POST", "/api/auth/login", Some(login("a-brand-new-passphrase")), None, true).await;
    assert_eq!(ok.status, StatusCode::OK);
    let old = app.call("POST", "/api/auth/login", Some(login("correct-horse-battery")), None, true).await;
    assert_eq!(old.status, StatusCode::UNPROCESSABLE_ENTITY);
}

#[tokio::test]
async fn reset_requests_reveal_nothing_and_links_expire() {
    let Some(app) = test_app().await else { return };
    let before = app.emails.lock().unwrap().len();
    let unknown = format!("nobody-{}@example.com", uuid::Uuid::now_v7());
    let r = app.call("POST", "/api/auth/password/forgot", Some(json!({"email": unknown})), None, true).await;
    assert_eq!(r.status, StatusCode::OK, "same answer for an unknown address");
    app.state.tasks.close();
    app.state.tasks.wait().await;
    assert_eq!(app.emails.lock().unwrap().len(), before, "and no email");

    let Some(app) = test_app().await else { return };
    let (_, me) = app.register().await;
    let email = me["email"].as_str().unwrap().to_string();
    app.call("POST", "/api/auth/password/forgot", Some(json!({"email": email})), None, true).await;
    let token = app.link_token(&email, "Reset").await;
    // Only this account's link: tests share the database and run in parallel.
    app.db
        .execute_raw(Statement::from_sql_and_values(
            sea_orm::DatabaseBackend::Postgres,
            "UPDATE email_tokens SET expires_at = now() - interval '1 minute' WHERE purpose = 'reset' AND email = $1",
            [email.clone().into()],
        ))
        .await
        .unwrap();
    let body = json!({"token": token, "password": "a-brand-new-passphrase"});
    let expired = app.call("POST", "/api/auth/password/reset", Some(body), None, true).await;
    assert_eq!(expired.status, StatusCode::UNPROCESSABLE_ENTITY, "{:?}", expired.body);

    // Three requests an hour per address: nobody can flood a stranger's inbox.
    for _ in 0..3 {
        app.call("POST", "/api/auth/password/forgot", Some(json!({"email": email})), None, true).await;
    }
    let flood = app.call("POST", "/api/auth/password/forgot", Some(json!({"email": email})), None, true).await;
    assert_eq!(flood.status, StatusCode::TOO_MANY_REQUESTS);
}

#[tokio::test]
async fn sign_up_sends_a_verification_link() {
    let Some(app) = test_app().await else { return };
    let (cookie, me) = app.register().await;
    assert_eq!(me["email_verified"], false);
    let email = me["email"].as_str().unwrap().to_string();
    let token = app.link_token(&email, "Confirm").await;
    let r = app.call("POST", "/api/auth/email/verify", Some(json!({"token": token})), None, true).await;
    assert_eq!(r.status, StatusCode::OK, "{:?}", r.body);
    assert_eq!(r.body["email_verified"], true);
    let again = app.call("POST", "/api/auth/email/verify", Some(json!({"token": token})), None, true).await;
    assert_eq!(again.status, StatusCode::UNPROCESSABLE_ENTITY, "single use");
    let resend = app.call("POST", "/api/auth/email/resend", None, Some(&cookie), true).await;
    assert_eq!(resend.body["already_verified"], true);
}

#[tokio::test]
async fn retention_keeps_what_the_privacy_page_promises() {
    use ascend_core::services::retention::{Policy, run};
    let Some(app) = test_app().await else { return };
    let (cookie, _) = app.register().await;
    let id = user_id(&app, &cookie).await;
    let db = &app.db;
    let exec = |sql: String| async move {
        db.execute_raw(Statement::from_string(sea_orm::DatabaseBackend::Postgres, sql)).await.unwrap();
    };
    let sub = |target: &str, passed: bool, days: i32| {
        format!(
            "INSERT INTO submissions (id, user_id, target_kind, target_slug, language, code, passed, passed_count, \
             total_count, runtime_ms, results, created_at) VALUES (gen_random_uuid(), '{id}', 'problem', '{target}', \
             'python', '-- {passed} {days}', {passed}, 0, 1, 1, '[]', now() - interval '{days} days')"
        )
    };
    // Target T: an old fail, an old pass, a fail after the pass, a recent fail.
    for (passed, days) in [(false, 200), (true, 190), (false, 185), (false, 1)] {
        exec(sub("retention-t", passed, days)).await;
    }
    // Target U: one old attempt, which is also the latest.
    exec(sub("retention-u", false, 300)).await;
    exec(format!(
        "INSERT INTO conversations (id, user_id, title, context, created_at, updated_at) VALUES \
         (gen_random_uuid(), '{id}', 'old', '{{}}', now() - interval '500 days', now() - interval '400 days'), \
         (gen_random_uuid(), '{id}', 'recent', '{{}}', now() - interval '500 days', now() - interval '10 days')"
    ))
    .await;
    exec(format!(
        "INSERT INTO ai_usage (user_id, day, requests, input_tokens, output_tokens) VALUES \
         ('{id}', current_date - 100, 1, 1, 1), ('{id}', current_date - 10, 1, 1, 1)"
    ))
    .await;
    exec(format!(
        "INSERT INTO activity_days (user_id, day) VALUES ('{id}', current_date - 450), ('{id}', current_date - 5)"
    ))
    .await;
    // Reports: closed long ago (goes), closed recently and open but old (stay).
    let report = |status: &str, created: i32, closed: Option<i32>| {
        let closed = closed.map_or("NULL".to_string(), |d| format!("now() - interval '{d} days'"));
        format!(
            "INSERT INTO content_reports (id, user_id, target_kind, target_slug, category, message, status, closed_at, \
             created_at) VALUES (gen_random_uuid(), '{id}', 'lesson', 'basics/intro/hello', 'other', 'retention', \
             '{status}', {closed}, now() - interval '{created} days')"
        )
    };
    exec(report("resolved", 500, Some(400))).await;
    exec(report("dismissed", 500, Some(100))).await;
    exec(report("open", 800, None)).await;

    // While another replica holds the round's lock, this one skips.
    let blocker = sea_orm::TransactionTrait::begin(&app.db).await.unwrap();
    blocker
        .execute_raw(Statement::from_sql_and_values(
            sea_orm::DatabaseBackend::Postgres,
            "SELECT pg_advisory_xact_lock($1)",
            [0x5245_5445_4e54_i64.into()],
        ))
        .await
        .unwrap();
    assert!(!run(&app.db, Policy::default()).await.unwrap().ran);
    blocker.rollback().await.unwrap();

    let report = run(&app.db, Policy::default()).await.unwrap();
    assert!(report.ran);
    let kept = |sql: &'static str| count(&app, sql, id);
    assert_eq!(
        kept("SELECT count(*)::bigint AS n FROM submissions WHERE user_id = $1 AND target_slug = 'retention-t'").await,
        2,
        "the latest attempt and the latest pass stay"
    );
    assert_eq!(
        kept("SELECT count(*)::bigint AS n FROM submissions WHERE user_id = $1 AND target_slug = 'retention-t' AND passed").await,
        1
    );
    assert_eq!(
        kept("SELECT count(*)::bigint AS n FROM submissions WHERE user_id = $1 AND target_slug = 'retention-u'").await,
        1
    );
    assert_eq!(kept("SELECT count(*)::bigint AS n FROM conversations WHERE user_id = $1").await, 1);
    assert_eq!(kept("SELECT count(*)::bigint AS n FROM ai_usage WHERE user_id = $1").await, 1);
    assert_eq!(kept("SELECT count(*)::bigint AS n FROM activity_days WHERE user_id = $1").await, 1);
    assert_eq!(
        kept("SELECT count(*)::bigint AS n FROM content_reports WHERE user_id = $1").await,
        2,
        "open reports and recently closed ones stay"
    );
}

#[tokio::test]
async fn csrf_rejects_requests_without_header_or_with_foreign_origin() {
    let Some(app) = test_app().await else { return };
    let (cookie, _) = app.register().await;
    let path = "/api/progress/lessons/basics/intro/hello";
    let no_header = app.call("PUT", path, Some(json!({"status": "completed"})), Some(&cookie), false).await;
    assert_eq!(no_header.status, StatusCode::FORBIDDEN);
    assert_eq!(no_header.body["code"], "csrf");

    let req = Request::builder()
        .method("PUT")
        .uri(path)
        .header("x-requested-with", "fetch")
        .header("origin", "https://evil.example")
        .header(header::COOKIE, &cookie)
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(r#"{"status":"completed"}"#))
        .unwrap();
    let res = app.router.clone().oneshot(req).await.unwrap();
    assert_eq!(res.status(), StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn a_retired_host_redirects_to_the_public_origin() {
    let Some(app) = test_app().await else { return };
    // A listed host (any case, with or without a port) gets a 308 to the
    // same path and query on the public origin, whatever the method.
    for (method, host) in [("GET", "old.example.test"), ("POST", "OLD.example.test:443")] {
        let req = Request::builder()
            .method(method)
            .uri("/learn/foundations?tab=quiz")
            .header(header::HOST, host)
            .body(Body::empty())
            .unwrap();
        let res = app.router.clone().oneshot(req).await.unwrap();
        assert_eq!(res.status(), StatusCode::PERMANENT_REDIRECT, "{method} {host}");
        assert_eq!(res.headers()[header::LOCATION], "http://localhost:8080/learn/foundations?tab=quiz");
    }
    // Any other host (the platform's health check, the private network) is served.
    for host in ["healthcheck.railway.app", "localhost:8080", "old.example.test.evil"] {
        let req = Request::builder().uri("/api/healthz").header(header::HOST, host).body(Body::empty()).unwrap();
        let res = app.router.clone().oneshot(req).await.unwrap();
        assert_eq!(res.status(), StatusCode::OK, "{host}");
    }
}

#[tokio::test]
async fn invite_only_sign_up_spends_each_code_once() {
    use ascend_core::auth::{AuthService, RegisterInput, invites};
    let Some(app) = test_app().await else { return };
    let auth = AuthService::new(app.db.clone(), Duration::from_secs(3600), Duration::from_secs(1800)).invite_only(true);
    let input = |invite: Option<&str>| RegisterInput {
        email: format!("i-{}@example.com", uuid::Uuid::now_v7()),
        password: "a long enough passphrase".into(),
        display_name: "I".into(),
        timezone: None,
        invite: invite.map(Into::into),
    };
    let refused = |r: Result<_, ascend_core::AppError>| match r {
        Err(ascend_core::AppError::Validation(m)) => assert!(m.contains("invite"), "{m}"),
        Err(e) => panic!("expected an invite refusal, got {e:?}"),
        Ok(_) => panic!("signed up without a valid invite"),
    };

    // No code, a malformed one, an unknown one.
    refused(auth.register(input(None), None).await);
    refused(auth.register(input(Some("not-a-code")), None).await);
    refused(auth.register(input(Some(&ascend_core::auth::token::generate())), None).await);

    // A two-use code creates two accounts, then stops.
    let code = invites::create(&app.db, 2, None, "two friends").await.unwrap();
    auth.register(input(Some(&code)), None).await.unwrap();
    auth.register(input(Some(&format!(" {code} "))), None).await.unwrap();
    refused(auth.register(input(Some(&code)), None).await);

    // A refused sign-up does not spend the code: a taken email rolls back.
    let one = invites::create(&app.db, 1, None, "").await.unwrap();
    let taken = input(Some(&one));
    let email = taken.email.clone();
    auth.register(taken, None).await.unwrap();
    let again = invites::create(&app.db, 1, None, "").await.unwrap();
    let mut dup = input(Some(&again));
    dup.email = email;
    assert!(matches!(auth.register(dup, None).await, Err(ascend_core::AppError::Conflict(_))));
    auth.register(input(Some(&again)), None).await.unwrap();

    // Expired codes and revoked codes are refused.
    let expired = invites::create(&app.db, 5, Some(chrono::Duration::seconds(-1)), "").await.unwrap();
    refused(auth.register(input(Some(&expired)), None).await);
    let revoked = invites::create(&app.db, 5, None, "revoke me").await.unwrap();
    let id = invites::list(&app.db).await.unwrap().into_iter().find(|i| i.note == "revoke me").unwrap().id;
    assert_eq!(invites::revoke(&app.db, &id).await.unwrap(), 1);
    refused(auth.register(input(Some(&revoked)), None).await);

    // Open sign-up ignores the field, and the UI is told which mode is on.
    let r = app.call("GET", "/api/features", None, None, false).await;
    assert_eq!(r.body["signups"], "open");
}

#[tokio::test]
async fn the_operator_api_manages_invites_with_the_admin_token() {
    let Some(app) = test_app().await else { return };
    let send = |method: &str, path: &str, token: Option<&str>, body: Option<Value>| {
        let mut req = Request::builder().method(method).uri(path).header("x-requested-with", "fetch");
        if let Some(t) = token {
            req = req.header(header::AUTHORIZATION, format!("Bearer {t}"));
        }
        let req = match body {
            Some(b) => req.header(header::CONTENT_TYPE, "application/json").body(Body::from(b.to_string())),
            None => req.body(Body::empty()),
        }
        .unwrap();
        let router = app.router.clone();
        async move {
            let res = router.oneshot(req).await.unwrap();
            let status = res.status();
            let bytes = axum::body::to_bytes(res.into_body(), usize::MAX).await.unwrap();
            (status, serde_json::from_slice::<Value>(&bytes).unwrap_or(Value::Null))
        }
    };
    const TOKEN: &str = "an-admin-token-that-is-long-enough-123";

    for token in [None, Some("wrong-token"), Some("")] {
        assert_eq!(send("GET", "/api/admin/invites", token, None).await.0, StatusCode::UNAUTHORIZED, "{token:?}");
    }
    let (status, made) =
        send("POST", "/api/admin/invites", Some(TOKEN), Some(json!({"uses": 3, "days": 7, "note": "operator test"})))
            .await;
    assert_eq!(status, StatusCode::OK, "{made}");
    let link = made["link"].as_str().unwrap();
    let code = link.split("invite=").nth(1).unwrap();
    assert!(link.starts_with("http://localhost:8080/register?invite=") && code.len() == 43, "{link}");
    assert_eq!(
        send("POST", "/api/admin/invites", Some(TOKEN), Some(json!({"days": 0}))).await.0,
        StatusCode::UNPROCESSABLE_ENTITY
    );

    let (_, list) = send("GET", "/api/admin/invites", Some(TOKEN), None).await;
    let mine = list.as_array().unwrap().iter().find(|i| i["note"] == "operator test").unwrap().clone();
    assert_eq!((mine["uses"].as_i64(), mine["max_uses"].as_i64()), (Some(0), Some(3)));
    assert!(!list.to_string().contains(code), "the list never shows codes");

    let id = mine["id"].as_str().unwrap();
    let (status, revoked) = send("DELETE", &format!("/api/admin/invites/{id}"), Some(TOKEN), None).await;
    assert_eq!((status, revoked["revoked"].as_i64()), (StatusCode::OK, Some(1)));
}

#[tokio::test]
async fn admins_manage_learners_and_every_change_is_audited() {
    let Some(app) = test_app().await else { return };
    let (admin, admin_user) = app.register().await;
    let (learner, learner_user) = app.register().await;
    let admin_id = admin_user["id"].as_str().unwrap().to_string();
    let learner_id = learner_user["id"].as_str().unwrap().to_string();
    let learner_email = learner_user["email"].as_str().unwrap().to_string();

    // Anonymous callers are asked to sign in; learners are refused.
    assert_eq!(app.call("GET", "/api/admin/overview", None, None, false).await.status, StatusCode::UNAUTHORIZED);
    assert_eq!(app.call("GET", "/api/admin/overview", None, Some(&admin), false).await.status, StatusCode::FORBIDDEN);

    // The first admin is made with the operator token.
    let req = Request::builder()
        .method("PUT")
        .uri("/api/admin/roles")
        .header("x-requested-with", "fetch")
        .header(header::AUTHORIZATION, "Bearer an-admin-token-that-is-long-enough-123")
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(json!({"email": admin_user["email"], "role": "admin"}).to_string()))
        .unwrap();
    let res = app.router.clone().oneshot(req).await.unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let me = app.call("GET", "/api/auth/me", None, Some(&admin), false).await;
    assert_eq!(me.body["role"], "admin", "the role applies to the existing session");

    let r = app.call("GET", "/api/admin/overview", None, Some(&admin), false).await;
    assert_eq!(r.status, StatusCode::OK, "{:?}", r.body);
    assert!(r.body["totals"]["users"].as_i64().unwrap() >= 2);
    assert_eq!(r.body["daily"].as_array().unwrap().len(), 30);

    // The learner reads a lesson and comments on it.
    let slug = "basics/intro/hello";
    let done = app
        .call(
            "PUT",
            &format!("/api/progress/lessons/{slug}"),
            Some(json!({"status": "completed"})),
            Some(&learner),
            true,
        )
        .await;
    assert_eq!(done.status, StatusCode::OK, "{:?}", done.body);
    let c = app
        .call(
            "POST",
            "/api/comments",
            Some(json!({"target_kind": "lesson", "target_slug": slug, "body": "secret words"})),
            Some(&learner),
            true,
        )
        .await;
    let comment_id = c.body["id"].as_str().unwrap().to_string();

    // Search finds the learner (and pattern characters are literal).
    let r = app
        .call("GET", &format!("/api/admin/users?q={learner_email}&sort=last_active"), None, Some(&admin), false)
        .await;
    assert_eq!((r.body["total"].as_i64(), r.body["items"][0]["id"].as_str()), (Some(1), Some(learner_id.as_str())));
    assert_eq!(r.body["items"][0]["lessons_completed"], 1);
    let r = app.call("GET", "/api/admin/users?q=%25&limit=1", None, Some(&admin), false).await;
    assert_eq!(r.body["total"], 0, "a literal % matches no email");
    assert_eq!(
        app.call("GET", "/api/admin/users?role=root", None, Some(&admin), false).await.status,
        StatusCode::UNPROCESSABLE_ENTITY
    );

    let r = app.call("GET", &format!("/api/admin/users/{learner_id}"), None, Some(&admin), false).await;
    assert_eq!(r.status, StatusCode::OK, "{:?}", r.body);
    assert_eq!(r.body["progress"]["lessons_completed"], 1);
    assert_eq!(r.body["counts"]["comments"], 1);
    assert!(!r.body.to_string().contains("password_hash") && !r.body.to_string().contains("argon2"));

    let r = app.call("GET", "/api/admin/content", None, Some(&admin), false).await;
    let lesson = &r.body["tracks"][0]["modules"][0]["lessons"][0];
    // Other tests share the database, so these are lower bounds.
    assert_eq!(lesson["slug"], slug);
    assert!(lesson["completed"].as_i64() >= Some(1) && lesson["comments"].as_i64() >= Some(1), "{lesson}");

    // Guard rails: no removing your own role, no deleting yourself or another admin.
    let r = app
        .call("PUT", &format!("/api/admin/users/{admin_id}/role"), Some(json!({"role": "user"})), Some(&admin), true)
        .await;
    assert_eq!(r.status, StatusCode::CONFLICT);
    assert_eq!(
        app.call("DELETE", &format!("/api/admin/users/{admin_id}"), None, Some(&admin), true).await.status,
        StatusCode::CONFLICT
    );
    let r = app
        .call("PUT", &format!("/api/admin/users/{learner_id}/role"), Some(json!({"role": "owner"})), Some(&admin), true)
        .await;
    assert_eq!(r.status, StatusCode::UNPROCESSABLE_ENTITY);

    // Submitted code: the learner sees their own attempts; an admin opens one
    // at a time, and each opening is audited without the code.
    let submission = uuid::Uuid::now_v7();
    app.db
        .execute_raw(Statement::from_sql_and_values(
            sea_orm::DatabaseBackend::Postgres,
            "INSERT INTO submissions (id, user_id, target_kind, target_slug, language, code, passed, passed_count, \
               total_count, results) VALUES ($1, $2, 'exercise', 'basics/intro/hello#add', 'python', \
               'def add(a, b): return a - b  # private attempt', false, 0, 2, '[]')",
            [submission.into(), uuid::Uuid::parse_str(&learner_id).unwrap().into()],
        ))
        .await
        .unwrap();
    let mine = app.call("GET", "/api/submissions/basics%2Fintro%2Fhello%23add", None, Some(&learner), false).await;
    assert_eq!(mine.status, StatusCode::OK, "{}", mine.body);
    assert_eq!(mine.body[0]["code"], "def add(a, b): return a - b  # private attempt");
    let (other, _) = app.register().await;
    let theirs = app.call("GET", "/api/submissions/basics%2Fintro%2Fhello%23add", None, Some(&other), false).await;
    assert_eq!(theirs.body, json!([]), "only your own attempts");
    let detail = app.call("GET", &format!("/api/admin/users/{learner_id}"), None, Some(&admin), false).await;
    assert!(!detail.body.to_string().contains("private attempt"), "the user page never lists code");
    let path = format!("/api/admin/submissions/{submission}/code");
    assert_eq!(app.call("POST", &path, Some(json!({})), Some(&learner), true).await.status, StatusCode::FORBIDDEN);
    let r = app.call("POST", &path, Some(json!({})), Some(&admin), true).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.body);
    assert_eq!(
        (r.body["code"].as_str(), r.body["user_id"].as_str()),
        (Some("def add(a, b): return a - b  # private attempt"), Some(learner_id.as_str()))
    );
    let missing = format!("/api/admin/submissions/{}/code", uuid::Uuid::now_v7());
    assert_eq!(app.call("POST", &missing, Some(json!({})), Some(&admin), true).await.status, StatusCode::NOT_FOUND);

    // Moderation, sign-out and deletion.
    let r = app.call("DELETE", &format!("/api/admin/comments/{comment_id}"), None, Some(&admin), true).await;
    assert_eq!(r.status, StatusCode::OK);
    let r = app.call("GET", "/api/admin/comments?include_deleted=true&limit=200", None, Some(&admin), false).await;
    let row = r.body["items"].as_array().unwrap().iter().find(|c| c["id"] == comment_id.as_str()).unwrap().clone();
    assert_eq!((row["deleted"].as_bool(), row["body"].as_str()), (Some(true), Some("")));

    let r =
        app.call("POST", &format!("/api/admin/users/{learner_id}/sign-out"), Some(json!({})), Some(&admin), true).await;
    assert_eq!(r.body["sessions"], 1);
    assert_eq!(app.call("GET", "/api/auth/me", None, Some(&learner), false).await.status, StatusCode::UNAUTHORIZED);

    // A reset link to hand over works without email, once.
    let r = app
        .call(
            "POST",
            &format!("/api/admin/users/{learner_id}/password-reset-link"),
            Some(json!({})),
            Some(&admin),
            true,
        )
        .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.body);
    let url = r.body["url"].as_str().unwrap();
    let token = url.split_once("#token=").expect("link carries a token").1;
    let body = json!({"token": token, "password": "a brand new passphrase 42"});
    let used = app.call("POST", "/api/auth/password/reset", Some(body.clone()), None, true).await;
    assert_eq!(used.status, StatusCode::OK, "{}", used.body);
    assert_eq!(used.body["email_verified"], false, "a handed-over link does not prove the address");
    assert_ne!(app.call("POST", "/api/auth/password/reset", Some(body), None, true).await.status, StatusCode::OK);
    let r = app
        .call(
            "POST",
            &format!("/api/admin/users/{}/password-reset-link", uuid::Uuid::now_v7()),
            Some(json!({})),
            Some(&admin),
            true,
        )
        .await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);

    assert_eq!(
        app.call("DELETE", &format!("/api/admin/users/{learner_id}"), None, Some(&admin), true).await.status,
        StatusCode::OK
    );
    assert_eq!(
        app.call("GET", &format!("/api/admin/users/{learner_id}"), None, Some(&admin), false).await.status,
        StatusCode::NOT_FOUND
    );

    // The log says who did what, and keeps no email or comment text.
    let r = app.call("GET", "/api/admin/audit?limit=200", None, Some(&admin), false).await;
    let mine: Vec<&Value> = r.body["items"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|e| e["target_id"] == learner_id.as_str() || e["target_id"] == admin_id.as_str())
        .collect();
    let actions: Vec<(&str, &str)> =
        mine.iter().map(|e| (e["action"].as_str().unwrap(), e["actor_label"].as_str().unwrap())).rev().collect();
    let by_admin = admin_user["email"].as_str().unwrap();
    assert_eq!(
        actions,
        [
            ("set_role", "operator token"),
            ("view_submission_code", by_admin),
            ("delete_comment", by_admin),
            ("sign_out_everywhere", by_admin),
            ("copy_password_reset_link", by_admin),
            ("delete_user", by_admin)
        ]
    );
    let text = serde_json::to_string(&mine).unwrap();
    assert!(
        !text.contains(&learner_email) && !text.contains("secret words") && !text.contains("private attempt"),
        "{text}"
    );

    assert_eq!(
        app.call("GET", "/api/admin/ai-usage?days=0", None, Some(&admin), false).await.status,
        StatusCode::UNPROCESSABLE_ENTITY
    );
    assert_eq!(app.call("GET", "/api/admin/ai-usage", None, Some(&admin), false).await.body["days"], 30);
}

#[tokio::test]
async fn reports_funnel_invite_attribution_and_the_weekly_digest() {
    use ascend_core::auth::{AuthService, RegisterInput, invites};
    let Some(app) = test_app().await else { return };
    let app = &app;
    let (admin, admin_user) = app.register().await;
    let (learner, learner_user) = app.register().await;
    let admin_email = admin_user["email"].as_str().unwrap().to_string();
    let learner_id = learner_user["id"].as_str().unwrap().to_string();
    let learner_email = learner_user["email"].as_str().unwrap().to_string();
    let token = |method: &str, path: &str, body: Value| {
        let req = Request::builder()
            .method(method)
            .uri(path)
            .header("x-requested-with", "fetch")
            .header(header::AUTHORIZATION, "Bearer an-admin-token-that-is-long-enough-123")
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(body.to_string()))
            .unwrap();
        let router = app.router.clone();
        async move { router.oneshot(req).await.unwrap().status() }
    };
    assert_eq!(token("PUT", "/api/admin/roles", json!({"email": admin_email, "role": "admin"})).await, StatusCode::OK);

    // A learner reports a problem; bad reports are refused.
    let slug = "basics/intro/hello";
    let report = |body: Value, cookie: Option<&str>| {
        let cookie = cookie.map(str::to_owned);
        async move { app.call("POST", "/api/reports", Some(body), cookie.as_deref(), true).await }
    };
    let good = json!({"target_kind": "lesson", "target_slug": slug, "category": "mistake",
                      "message": "The second example adds 2 and 2 and gets 5, private detail"});
    assert_eq!(report(good.clone(), None).await.status, StatusCode::UNAUTHORIZED);
    let mut bad = good.clone();
    bad["category"] = json!("rant");
    assert_eq!(report(bad, Some(&learner)).await.status, StatusCode::UNPROCESSABLE_ENTITY);
    let mut bad = good.clone();
    bad["message"] = json!("short");
    assert_eq!(report(bad, Some(&learner)).await.status, StatusCode::UNPROCESSABLE_ENTITY);
    let mut bad = good.clone();
    bad["target_slug"] = json!("basics/intro/nope");
    assert_eq!(report(bad, Some(&learner)).await.status, StatusCode::NOT_FOUND);
    let r = report(good, Some(&learner)).await;
    assert_eq!(r.status, StatusCode::OK, "{:?}", r.body);
    let report_id = r.body["id"].as_str().unwrap().to_string();

    // Admins see the queue; learners do not.
    assert_eq!(app.call("GET", "/api/admin/reports", None, Some(&learner), false).await.status, StatusCode::FORBIDDEN);
    let r = app.call("GET", "/api/admin/reports?status=open&limit=200", None, Some(&admin), false).await;
    let row = r.body["items"].as_array().unwrap().iter().find(|x| x["id"] == report_id.as_str()).unwrap().clone();
    assert_eq!(
        (row["target_title"].as_str(), row["reporter_email"].as_str()),
        (Some("Hello"), Some(learner_email.as_str()))
    );
    assert!(row["attempt"].is_null(), "lesson reports carry no attempt");
    assert_eq!(
        app.call("GET", "/api/admin/reports?status=later", None, Some(&admin), false).await.status,
        StatusCode::UNPROCESSABLE_ENTITY
    );
    let close = |status: &str| {
        let body = json!({ "status": status });
        let path = format!("/api/admin/reports/{report_id}");
        let admin = admin.clone();
        async move { app.call("PUT", &path, Some(body), Some(&admin), true).await }
    };
    assert_eq!(close("later").await.status, StatusCode::UNPROCESSABLE_ENTITY);
    let r = close("resolved").await;
    assert_eq!(
        (r.body["status"].as_str(), r.body["closed_by"].as_str()),
        (Some("resolved"), Some(admin_email.as_str()))
    );
    assert!(r.body["closed_at"].is_string());
    let r = app.call("GET", &format!("/api/admin/users/{learner_id}"), None, Some(&admin), false).await;
    assert_eq!(r.body["reports"].as_array().unwrap().len(), 1);
    let r = app.call("GET", "/api/admin/audit?limit=200", None, Some(&admin), false).await;
    let entry = r.body["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["detail"]["report"] == report_id.as_str())
        .unwrap()
        .clone();
    assert_eq!(
        (entry["action"].as_str(), entry["detail"]["to"].as_str()),
        (Some("set_report_status"), Some("resolved"))
    );
    assert!(!entry.to_string().contains("private detail"), "the log never holds the report text");

    // A report on a coding problem carries the reporter's latest attempt.
    let attempt = uuid::Uuid::now_v7();
    app.db
        .execute_raw(Statement::from_sql_and_values(
            sea_orm::DatabaseBackend::Postgres,
            "INSERT INTO submissions (id, user_id, target_kind, target_slug, language, code, passed, passed_count, \
               total_count, results) VALUES ($1, $2, 'problem', 'add-two', 'python', 'def add_two(a, b): return 4', \
               false, 1, 2, '[]')",
            [attempt.into(), uuid::Uuid::parse_str(&learner_id).unwrap().into()],
        ))
        .await
        .unwrap();
    let on_problem = json!({"target_kind": "problem", "target_slug": "add-two", "category": "broken",
                            "message": "My answer is right but test 2 says otherwise"});
    let r = report(on_problem, Some(&learner)).await;
    assert_eq!(r.status, StatusCode::OK, "{:?}", r.body);
    let problem_report = r.body["id"].as_str().unwrap().to_string();
    let r = app.call("GET", "/api/admin/reports?status=open&limit=200", None, Some(&admin), false).await;
    let row = r.body["items"].as_array().unwrap().iter().find(|x| x["id"] == problem_report.as_str()).unwrap().clone();
    assert_eq!(row["attempt"]["id"], attempt.to_string());
    assert_eq!((row["attempt"]["passed_count"].as_i64(), row["attempt"]["total_count"].as_i64()), (Some(1), Some(2)));
    assert!(!row.to_string().contains("return 4"), "the queue never holds code");
    let r =
        app.call("POST", &format!("/api/admin/submissions/{attempt}/code"), Some(json!({})), Some(&admin), true).await;
    assert_eq!(r.body["code"], "def add_two(a, b): return 4");

    // The funnel: finishing the only lesson of a module finishes the module.
    let done = app
        .call(
            "PUT",
            &format!("/api/progress/lessons/{slug}"),
            Some(json!({"status": "completed"})),
            Some(&learner),
            true,
        )
        .await;
    assert_eq!(done.status, StatusCode::OK);
    let r = app.call("GET", "/api/admin/funnel", None, Some(&admin), false).await;
    assert_eq!(r.status, StatusCode::OK, "{:?}", r.body);
    let cohorts = r.body["cohorts"].as_array().unwrap();
    assert_eq!(cohorts.len(), 12);
    let this_week = cohorts.last().unwrap();
    assert!(
        this_week["signed_up"].as_i64() >= Some(2) && this_week["completed_module"].as_i64() >= Some(1),
        "{this_week}"
    );
    assert_eq!(this_week["week2_eligible"], 0, "a cohort is not judged before its second week is over");
    assert_eq!(
        app.call("GET", "/api/admin/funnel?weeks=2", None, Some(&admin), false).await.status,
        StatusCode::UNPROCESSABLE_ENTITY
    );

    // Accounts remember the invite they came from.
    let auth = AuthService::new(app.db.clone(), Duration::from_secs(3600), Duration::from_secs(1800)).invite_only(true);
    let note = format!("attribution {}", uuid::Uuid::now_v7());
    let code = invites::create(&app.db, 1, None, &note).await.unwrap();
    let invited = format!("inv-{}@example.com", uuid::Uuid::now_v7());
    auth.register(
        RegisterInput {
            email: invited.clone(),
            password: "a long enough passphrase".into(),
            display_name: "Invited".into(),
            timezone: None,
            invite: Some(code),
        },
        None,
    )
    .await
    .unwrap();
    let r = app.call("GET", "/api/admin/invites", None, Some(&admin), false).await;
    let inv = r.body.as_array().unwrap().iter().find(|i| i["note"] == note.as_str()).unwrap().clone();
    assert_eq!(inv["accounts"], 1);
    let r = app
        .call("GET", &format!("/api/admin/users?invite={}", inv["id"].as_str().unwrap()), None, Some(&admin), false)
        .await;
    assert_eq!((r.body["total"].as_i64(), r.body["items"][0]["email"].as_str()), (Some(1), Some(invited.as_str())));
    assert_eq!(r.body["items"][0]["invite_note"], note.as_str());
    assert_eq!(
        app.call("GET", "/api/admin/users?invite=zz", None, Some(&admin), false).await.status,
        StatusCode::UNPROCESSABLE_ENTITY
    );

    // The weekly digest: on by default, per admin, with a preview.
    let r = app.call("GET", "/api/admin/digest", None, Some(&admin), false).await;
    assert_eq!(
        (r.body["subscribed"].as_bool(), r.body["mail_enabled"].as_bool()),
        (Some(true), Some(true)),
        "{:?}",
        r.body
    );
    assert!(r.body["preview"]["subject"].as_str().unwrap().starts_with("Ascend, week of"));
    let r = app.call("PUT", "/api/admin/digest", Some(json!({"subscribed": false})), Some(&admin), true).await;
    assert_eq!(r.status, StatusCode::OK);
    assert_eq!(app.call("GET", "/api/admin/digest", None, Some(&admin), false).await.body["subscribed"], false);
    assert_eq!(token("PUT", "/api/admin/digest", json!({"subscribed": true})).await, StatusCode::UNPROCESSABLE_ENTITY);
    app.call("PUT", "/api/admin/digest", Some(json!({"subscribed": true})), Some(&admin), true).await;

    // A week long past, so no other test or real week shares the claim.
    let digest = &app.state.digest;
    app.db.execute_unprepared("DELETE FROM admin_digest_weeks WHERE week = '2001-01-01'").await.unwrap();
    let monday = chrono::DateTime::parse_from_rfc3339("2001-01-01T17:00:00Z").unwrap().with_timezone(&chrono::Utc);
    let early = chrono::DateTime::parse_from_rfc3339("2001-01-01T09:00:00Z").unwrap().with_timezone(&chrono::Utc);
    assert_eq!(digest.send_if_due(&app.state.mailer, early).await.unwrap(), None, "not before Monday afternoon");
    let sent = digest.send_if_due(&app.state.mailer, monday).await.unwrap();
    assert!(sent.is_some_and(|n| n >= 1), "{sent:?}");
    assert_eq!(digest.send_if_due(&app.state.mailer, monday).await.unwrap(), None, "each week is sent once");
    let mail = app
        .emails
        .lock()
        .unwrap()
        .iter()
        .find(|e| e.to == admin_email && e.subject.starts_with("Ascend, week"))
        .cloned()
        .expect("digest to the admin");
    assert!(mail.subject.starts_with("Ascend, week of 25 Dec"), "{}", mail.subject);
    assert!(
        mail.html.contains("/admin") && !mail.text.contains(&learner_email) && !mail.text.contains("private detail")
    );
    app.db.execute_unprepared("DELETE FROM admin_digest_weeks WHERE week = '2001-01-01'").await.unwrap();
}

#[tokio::test]
async fn a_new_podcast_feed_url_revokes_the_old_one() {
    let Some(app) = test_app().await else { return };
    let (_, user) = app.register().await;
    let id: uuid::Uuid = user["id"].as_str().unwrap().parse().unwrap();
    let audio = &app.state.audio;
    assert!(!audio.has_feed(id).await.unwrap());
    let first = audio.new_feed(id).await.unwrap();
    assert_eq!(audio.feed_owner(&first).await.unwrap(), id);
    let second = audio.new_feed(id).await.unwrap();
    assert_eq!(audio.feed_owner(&second).await.unwrap(), id);
    assert!(
        matches!(audio.feed_owner(&first).await, Err(ascend_core::AppError::NotFound(_))),
        "the old URL stops working"
    );
    assert!(matches!(audio.feed_owner("not-a-token").await, Err(ascend_core::AppError::NotFound(_))));
    // Without a bucket configured, audio is off and its routes are absent.
    let r = app.call("GET", &format!("/api/audio/feed/{second}.xml"), None, None, false).await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);
    let r = app.call("GET", "/api/features", None, None, false).await;
    assert_eq!(r.body["audio"], false);
}

/// An S3 stand-in for the audio bucket: path-style `/<bucket>/<key>`, GET,
/// PUT and DELETE, signatures ignored.
type Objects = Arc<std::sync::Mutex<std::collections::HashMap<String, Vec<u8>>>>;

async fn fake_bucket() -> (String, Objects) {
    use axum::extract::{Request, State};
    use axum::response::IntoResponse;
    let objects: Objects = Arc::default();
    let app = Router::new().fallback(|State(objects): State<Objects>, req: Request| async move {
        let key = req.uri().path().trim_start_matches("/audio/").to_string();
        let method = req.method().clone();
        let body = axum::body::to_bytes(req.into_body(), usize::MAX).await.unwrap();
        let mut objects = objects.lock().unwrap();
        match method.as_str() {
            "GET" => match objects.get(&key) {
                Some(b) => (StatusCode::OK, b.clone()).into_response(),
                None => StatusCode::NOT_FOUND.into_response(),
            },
            "PUT" => {
                objects.insert(key, body.to_vec());
                StatusCode::OK.into_response()
            }
            "DELETE" => {
                objects.remove(&key);
                StatusCode::NO_CONTENT.into_response()
            }
            _ => StatusCode::METHOD_NOT_ALLOWED.into_response(),
        }
    });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let app = app.with_state(objects.clone());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (format!("http://{addr}"), objects)
}

#[tokio::test]
async fn listening_counts_and_the_daily_review_follows_the_schedule() {
    let (endpoint, objects) = fake_bucket().await;
    let Some(app) = test_app_with(|c| {
        c.audio = Some(ascend_core::config::AudioStorage {
            endpoint,
            bucket: "audio".into(),
            region: "auto".into(),
            path_style: true,
            access_key_id: "test".into(),
            secret_access_key: SecretString::from("test-secret".to_string()),
        })
    })
    .await
    else {
        return;
    };
    // Published: the lesson's episode, its two questions spoken, the fixed
    // clips. Each clip is distinct bytes, so the join can be checked.
    let clip = |name: &str, len: usize, byte: u8| {
        objects.lock().unwrap().insert(format!("audio/{name}.mp3"), vec![byte; len]);
        json!({"name": name, "duration": len as f64 / 12_000.0, "bytes": len})
    };
    let mut clips = vec![];
    for (i, key) in ["intro", "outro", "n1", "n2"].into_iter().enumerate() {
        let mut c = clip(&format!("q-daily-{key}"), 1_200 * (i + 1), i as u8);
        c["daily"] = json!(key);
        clips.push(c);
    }
    let mut questions = vec![];
    for n in 1..=2u8 {
        let mut c = clip(&format!("q-intro-hello-{n}"), 24_000, 10 + n);
        c["lesson"] = json!("basics/intro/hello");
        c["question"] = json!(n);
        questions.push(c);
    }
    let manifest = json!({
        "episodes": [{"name": "hello", "title": "Hello", "lesson": "hello", "review": null, "track": "basics",
                      "module": "intro", "module_title": "Intro", "order": 1, "duration": 300.0, "bytes": 1000,
                      "published": "2026-10-09T12:00:00Z"}],
        "questions": questions,
        "clips": clips,
    });
    objects.lock().unwrap().insert("manifest.json".into(), serde_json::to_vec(&manifest).unwrap());

    let (cookie, user) = app.register().await;
    let id: uuid::Uuid = user["id"].as_str().unwrap().parse().unwrap();
    let r = app.call("GET", "/api/audio/review", None, Some(&cookie), false).await;
    assert_eq!((r.status, &r.body), (StatusCode::OK, &Value::Null), "nothing studied, nothing to review");

    // Listening saves the place, and finishing the episode counts.
    let r = app.call("PUT", "/api/audio/listens/hello", Some(json!({"position": 42.5})), Some(&cookie), true).await;
    assert_eq!(r.status, StatusCode::NO_CONTENT);
    let r = app.call("GET", "/api/audio", None, Some(&cookie), false).await;
    assert_eq!(r.body["listens"]["hello"], json!({"position": 42.5, "heard": false}));
    let r = app.call("PUT", "/api/audio/listens/nope", Some(json!({"position": 1})), Some(&cookie), true).await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);
    let r = app
        .call("PUT", "/api/audio/listens/hello", Some(json!({"position": 9999, "finished": true})), Some(&cookie), true)
        .await;
    assert_eq!(r.status, StatusCode::NO_CONTENT);
    let r = app.call("GET", "/api/audio", None, Some(&cookie), false).await;
    assert_eq!(r.body["listens"]["hello"], json!({"position": 300.0, "heard": true}), "clamped to the episode");
    let r = app.call("GET", "/api/progress", None, Some(&cookie), false).await;
    assert!(r.body["in_progress_slugs"].as_array().unwrap().contains(&json!("basics/intro/hello")), "{:?}", r.body);

    // The heard lesson's questions make today's review, joined in order.
    let r = app.call("GET", "/api/audio/review", None, Some(&cookie), false).await;
    assert_eq!(r.status, StatusCode::OK, "{:?}", r.body);
    let review = r.body.clone();
    let items = review["items"].as_array().unwrap();
    assert_eq!(items.len(), 2);
    assert_eq!(items[0]["question"], "basics/intro/hello#1");
    assert_eq!(items[0]["lesson_title"], "Hello");
    assert_eq!(items[0]["start"], json!(0.1), "after the 1,200-byte intro");
    assert_eq!(items[1]["start"], json!((1_200 + 3_600 + 24_000) as f64 / 12_000.0));
    let expected: Vec<u8> =
        [vec![0u8; 1_200], vec![2; 3_600], vec![11; 24_000], vec![3; 4_800], vec![12; 24_000], vec![1; 2_400]].concat();
    assert_eq!(review["bytes"], json!(expected.len()));
    {
        let objects = objects.lock().unwrap();
        let stored: Vec<_> = objects.iter().filter(|(k, _)| k.starts_with("reviews/")).collect();
        assert_eq!(stored.len(), 1);
        assert_eq!(stored[0].1, &expected, "the clips are joined byte for byte");
    }
    let day = review["day"].as_str().unwrap().to_string();
    let schedule = |q: &'static str| {
        let db = app.db.clone();
        async move {
            let row = db
                .query_one_raw(Statement::from_sql_and_values(
                    sea_orm::DatabaseBackend::Postgres,
                    "SELECT box, (due - current_date) AS days FROM review_items WHERE user_id = $1 AND question = $2",
                    [id.into(), q.into()],
                ))
                .await
                .unwrap()
                .unwrap();
            (row.try_get::<i16>("", "box").unwrap(), row.try_get::<i32>("", "days").unwrap())
        }
    };
    assert_eq!(schedule("basics/intro/hello#1").await, (1, 1), "heard once: box 1, due tomorrow");
    let again = app.call("GET", "/api/audio/review", None, Some(&cookie), false).await;
    assert_eq!(again.body["items"], review["items"], "one review a day");

    // Marks: a miss sends the question back to box 1; the quiz feeds the schedule.
    let graded = app
        .call(
            "POST",
            &format!("/api/audio/review/{day}/grade"),
            Some(json!({"question": "basics/intro/hello#2", "got": false})),
            Some(&cookie),
            true,
        )
        .await;
    assert_eq!(graded.body["items"][1]["got"], false);
    let r = app
        .call("POST", "/api/quizzes/basics/intro/hello/grade", Some(json!({"answers": [1, 0]})), Some(&cookie), true)
        .await;
    assert_eq!(r.status, StatusCode::OK);
    assert_eq!(schedule("basics/intro/hello#2").await, (1, 1));
    assert_eq!(schedule("basics/intro/hello#1").await, (1, 1), "a correct answer leaves a scheduled question alone");

    // The podcast feed carries the review, its MP3 and its chapters.
    let token = app.state.audio.new_feed(id).await.unwrap();
    let r = app.call("GET", &format!("/api/audio/feed/{token}.xml"), None, None, false).await;
    assert_eq!(r.status, StatusCode::OK);
    let r = app.call("GET", &format!("/api/audio/feed/{token}/review-{day}.chapters.json"), None, None, false).await;
    assert_eq!(r.body["chapters"][1]["title"], "Question 2: Hello");
    let r = app.call("GET", &format!("/api/audio/feed/{token}/review-{day}.mp3"), None, None, false).await;
    assert_eq!(r.status, StatusCode::TEMPORARY_REDIRECT);
    assert!(r.headers[header::LOCATION].to_str().unwrap().contains("/audio/reviews/"));

    // After 30 days the review and its episode go.
    app.db
        .execute_raw(Statement::from_sql_and_values(
            sea_orm::DatabaseBackend::Postgres,
            "UPDATE audio_reviews SET day = day - 40 WHERE user_id = $1",
            [id.into()],
        ))
        .await
        .unwrap();
    assert!(app.state.review.expire(30).await.unwrap() >= 1);
    assert!(!objects.lock().unwrap().keys().any(|k| k.starts_with("reviews/")), "the episode is deleted");
}

#[tokio::test]
async fn progress_quiz_and_roadmap() {
    let Some(app) = test_app().await else { return };
    let (cookie, _) = app.register().await;

    let missing = app
        .call(
            "PUT",
            "/api/progress/lessons/basics/intro/nope",
            Some(json!({"status": "completed"})),
            Some(&cookie),
            true,
        )
        .await;
    assert_eq!(missing.status, StatusCode::NOT_FOUND);

    let done = app
        .call(
            "PUT",
            "/api/progress/lessons/basics/intro/hello",
            Some(json!({"status": "completed"})),
            Some(&cookie),
            true,
        )
        .await;
    assert_eq!(done.status, StatusCode::OK);
    // Upsert: repeating is idempotent.
    let again = app
        .call(
            "PUT",
            "/api/progress/lessons/basics/intro/hello",
            Some(json!({"status": "completed"})),
            Some(&cookie),
            true,
        )
        .await;
    assert_eq!(again.status, StatusCode::OK);

    let wrong_len = app
        .call("POST", "/api/quizzes/basics/intro/hello/grade", Some(json!({"answers": [1]})), Some(&cookie), true)
        .await;
    assert_eq!(wrong_len.status, StatusCode::UNPROCESSABLE_ENTITY);
    let graded = app
        .call("POST", "/api/quizzes/basics/intro/hello/grade", Some(json!({"answers": [1, 0]})), Some(&cookie), true)
        .await;
    assert_eq!(graded.status, StatusCode::OK);
    assert_eq!(graded.body["score"], 1);
    assert_eq!(graded.body["total"], 2);
    assert_eq!(graded.body["questions"][1]["answer"], 1, "answers revealed only after grading");

    let summary = app.call("GET", "/api/progress", None, Some(&cookie), false).await;
    assert_eq!(summary.body["lessons_completed"], 1);
    assert_eq!(summary.body["streak_days"], 1);

    let roadmap = app.call("GET", "/api/roadmap", None, Some(&cookie), false).await;
    assert_eq!(roadmap.status, StatusCode::OK);
    assert!(roadmap.body["next_lesson"].is_null(), "only lesson is complete");

    let pref = app
        .call(
            "PUT",
            "/api/progress/modules/basics/intro",
            Some(json!({"preference": "confident"})),
            Some(&cookie),
            true,
        )
        .await;
    assert_eq!(pref.status, StatusCode::OK);
    let summary = app.call("GET", "/api/progress", None, Some(&cookie), false).await;
    assert_eq!(summary.body["module_preferences"]["basics/intro"], "confident");
}

#[tokio::test]
async fn lesson_payload_hides_quiz_answers() {
    let Some(app) = test_app().await else { return };
    let r = app.call("GET", "/api/lessons/basics/intro/hello", None, None, false).await;
    assert_eq!(r.status, StatusCode::OK);
    let body = r.body["body"].as_str().unwrap();
    assert!(body.contains("```quiz"));
    assert!(!body.contains("Arithmetic."), "quiz explanations leaked into the lesson body");
    assert!(!body.contains("\"answer\""), "quiz answers leaked into the lesson body");
    assert!(r.headers.contains_key(header::ETAG));
    let etag = r.headers[header::ETAG].to_str().unwrap().to_string();
    let req = Request::builder()
        .uri("/api/lessons/basics/intro/hello")
        .header(header::IF_NONE_MATCH, etag)
        .body(Body::empty())
        .unwrap();
    let res = app.router.clone().oneshot(req).await.unwrap();
    assert_eq!(res.status(), StatusCode::NOT_MODIFIED);
}

#[tokio::test]
async fn submissions_are_graded_on_the_server() {
    let Some(app) = test_app().await else { return };
    if grader().is_none() {
        return;
    }
    let (cookie, _) = app.register().await;
    let submit = |body: Value| app.call("POST", "/api/submissions", Some(body), Some(&cookie), true);

    // What the browser claims is ignored; the server runs the code.
    let wrong = submit(json!({"target_kind": "problem", "target_slug": "add-two", "language": "python",
        "code": "def add_two(a, b):\n    return a - b\n", "passed_count": 2, "total_count": 2, "results": []}))
    .await;
    assert_eq!(wrong.status, StatusCode::OK, "{:?}", wrong.body);
    assert_eq!(wrong.body["passed"], false);
    assert_eq!(wrong.body["passed_count"], 0);
    assert_eq!(wrong.body["tests"].as_array().unwrap().len(), 2, "hidden tests are graded too");
    let summary = app.call("GET", "/api/progress", None, Some(&cookie), false).await;
    assert_eq!(summary.body["problems_solved"], 0);

    let right = submit(json!({"target_kind": "problem", "target_slug": "add-two", "language": "python",
        "code": "def add_two(a, b):\n    return a + b\n"}))
    .await;
    assert_eq!(right.body["passed"], true, "{:?}", right.body);
    assert_eq!(right.body["passed_count"], 2);
    assert_eq!(right.body["compile_error"], Value::Null);
    let summary = app.call("GET", "/api/progress", None, Some(&cookie), false).await;
    assert_eq!(summary.body["problems_solved"], 1);

    let broken = submit(json!({"target_kind": "problem", "target_slug": "add-two", "language": "python",
        "code": "def add_two(a, b:\n"}))
    .await;
    assert_eq!(broken.body["passed"], false);
    assert!(broken.body["compile_error"].as_str().unwrap().contains("SyntaxError"), "{:?}", broken.body);

    // Exercises, in each language the exercise offers.
    let exercise = "basics/intro/hello#add";
    let js = submit(json!({"target_kind": "exercise", "target_slug": exercise, "language": "javascript",
        "code": "function add(a, b) { return a + b; }"}))
    .await;
    assert_eq!(js.body["passed"], true, "{:?}", js.body);
    // TypeScript runs as the browser's stripped JavaScript.
    let ts = submit(json!({"target_kind": "exercise", "target_slug": exercise, "language": "typescript",
        "code": "function add(a: number, b: number): number { return a + b; }"}))
    .await;
    assert_eq!(ts.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(ts.body["message"].as_str().unwrap().contains("compiled"), "{:?}", ts.body);
    let ts = submit(json!({"target_kind": "exercise", "target_slug": exercise, "language": "typescript",
        "code": "function add(a: number, b: number): number { return a + b; }",
        "compiled": "function add(a, b) { return a + b; }"}))
    .await;
    assert_eq!(ts.body["passed"], true, "{:?}", ts.body);
    assert_eq!(ts.body["language"], "typescript");

    for (body, why) in [
        (
            json!({"target_kind": "problem", "target_slug": "add-two", "language": "javascript", "code": "x"}),
            "not offered",
        ),
        (json!({"target_kind": "problem", "target_slug": "add-two", "language": "cobol", "code": "x"}), "unsupported"),
        (
            json!({"target_kind": "exercise", "target_slug": "basics/intro/hello#nope", "language": "python", "code": "x"}),
            "no such exercise",
        ),
    ] {
        let r = submit(body).await;
        assert!(
            r.status == StatusCode::UNPROCESSABLE_ENTITY || r.status == StatusCode::NOT_FOUND,
            "{why}: {:?}",
            r.status
        );
    }
    let solution = app.call("GET", "/api/problems/add-two/solution", None, None, false).await;
    assert_eq!(solution.status, StatusCode::UNAUTHORIZED, "editorial requires login");
}

#[tokio::test]
async fn comments_threading_and_authorisation() {
    let Some(app) = test_app().await else { return };
    let (alice, _) = app.register().await;
    let (bob, _) = app.register().await;
    let root = app
        .call(
            "POST",
            "/api/comments",
            Some(json!({"target_kind": "lesson", "target_slug": "basics/intro/hello", "body": "Question?"})),
            Some(&alice),
            true,
        )
        .await;
    assert_eq!(root.status, StatusCode::OK);
    let root_id = root.body["id"].as_str().unwrap().to_string();
    let reply = app
        .call("POST", "/api/comments", Some(json!({"target_kind": "lesson", "target_slug": "basics/intro/hello", "body": "Answer.", "parent_id": root_id})), Some(&bob), true)
        .await;
    assert_eq!(reply.status, StatusCode::OK);
    let reply_id = reply.body["id"].as_str().unwrap().to_string();
    let nested = app
        .call("POST", "/api/comments", Some(json!({"target_kind": "lesson", "target_slug": "basics/intro/hello", "body": "Too deep", "parent_id": reply_id})), Some(&alice), true)
        .await;
    assert_eq!(nested.status, StatusCode::UNPROCESSABLE_ENTITY, "only one level of nesting");

    let forbidden = app.call("DELETE", &format!("/api/comments/{root_id}"), None, Some(&bob), true).await;
    assert_eq!(forbidden.status, StatusCode::FORBIDDEN);
    let deleted = app.call("DELETE", &format!("/api/comments/{root_id}"), None, Some(&alice), true).await;
    assert_eq!(deleted.status, StatusCode::OK);

    let list = app.call("GET", "/api/comments?kind=lesson&slug=basics/intro/hello", None, None, false).await;
    let mine = list.body.as_array().unwrap().iter().find(|c| c["id"] == root_id.as_str()).expect("root still present");
    assert_eq!(mine["deleted"], true);
    assert_eq!(mine["body"], "");
    assert_eq!(mine["replies"].as_array().unwrap().len(), 1, "replies survive a soft-deleted parent");
}

#[tokio::test]
async fn ai_features_degrade_gracefully_without_a_key() {
    let Some(app) = test_app().await else { return };
    let (cookie, _) = app.register().await;
    let status = app.call("GET", "/api/coach/status", None, Some(&cookie), false).await;
    assert_eq!(status.status, StatusCode::OK);
    assert_eq!(status.body["enabled"], false);
    let start = app
        .call("POST", "/api/interviews", Some(json!({"kind": "coding", "assistant_mode": "solo"})), Some(&cookie), true)
        .await;
    assert_eq!(start.status, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(start.body["code"], "ai_disabled");
    let short = app
        .call("POST", "/api/coach/roadmap-suggestions", Some(json!({"background": "too short"})), Some(&cookie), true)
        .await;
    assert_eq!(short.status, StatusCode::UNPROCESSABLE_ENTITY, "input validated before the model is needed");
    let suggest = app
        .call(
            "POST",
            "/api/coach/roadmap-suggestions",
            Some(json!({"background": "Five years of backend work in Go and Postgres."})),
            Some(&cookie),
            true,
        )
        .await;
    assert_eq!(suggest.status, StatusCode::SERVICE_UNAVAILABLE);
}

#[tokio::test]
async fn spa_fallback_serves_index_for_client_routes() {
    let Some(app) = test_app().await else { return };
    let req = Request::builder().uri("/learn/basics/intro/hello").body(Body::empty()).unwrap();
    let res = app.router.clone().oneshot(req).await.unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    assert!(res.headers()[header::CONTENT_TYPE].to_str().unwrap().starts_with("text/html"));
    assert_eq!(res.headers()[header::CACHE_CONTROL], "no-cache");

    // A chunk from a previous build is a 404, not the SPA shell served as JS.
    let req = Request::builder().uri("/assets/index-OLDBUILD.js").body(Body::empty()).unwrap();
    let res = app.router.clone().oneshot(req).await.unwrap();
    assert_eq!(res.status(), StatusCode::NOT_FOUND);
    assert_eq!(res.headers()[header::CACHE_CONTROL], "no-store");
}

#[tokio::test]
async fn boot_migrations_are_locked_and_tolerate_a_newer_schema() {
    let Some(app) = test_app().await else { return };
    // Two replicas booting at once: both succeed, neither re-applies anything.
    let (a, b) = tokio::join!(ascend_api::migrate::run(&app.db), ascend_api::migrate::run(&app.db));
    assert_eq!(a.unwrap(), ascend_api::migrate::Plan::UpToDate);
    assert_eq!(b.unwrap(), ascend_api::migrate::Plan::UpToDate);

    // A rollback: the database knows a migration this build does not. The
    // row is removed again before any assertion can fail.
    let exec = |sql: &'static str| app.db.execute_raw(Statement::from_string(sea_orm::DatabaseBackend::Postgres, sql));
    exec("INSERT INTO seaql_migrations (version, applied_at) VALUES ('m9999_from_the_future', 0)").await.unwrap();
    let plan = ascend_api::migrate::run(&app.db).await;
    exec("DELETE FROM seaql_migrations WHERE version = 'm9999_from_the_future'").await.unwrap();
    assert_eq!(plan.unwrap(), ascend_api::migrate::Plan::SchemaAhead(vec!["m9999_from_the_future".into()]));
}

#[tokio::test]
async fn ai_budget_reservation_cannot_be_overshot_by_concurrency() {
    let Some(app) = test_app().await else { return };
    let (_, user) = app.register().await;
    let user_id: uuid::Uuid = user["id"].as_str().unwrap().parse().unwrap();
    let budget = app.state.coach.budget().clone();
    // The test config allows 10 requests per day. Fire 30 at once.
    let attempts = (0..30).map(|_| {
        let b = budget.clone();
        tokio::spawn(async move { b.reserve(user_id, &mut tiny_request(50)).await.ok() })
    });
    let mut holds = Vec::new();
    for h in attempts {
        if let Some(hold) = h.await.unwrap() {
            holds.push(hold);
        }
    }
    assert_eq!(holds.len(), 10, "exactly the daily limit may be reserved");
    assert_eq!(budget.status(user_id).await.unwrap().requests_used, 10);

    // Settling records actual usage, including prompt-cache tokens.
    let usage = ascend_core::ai::Usage {
        input_tokens: 1200,
        output_tokens: 300,
        cache_read_input_tokens: 5000,
        cache_creation_input_tokens: 0,
    };
    holds.pop().unwrap().settle(usage).await.unwrap();
    holds.pop().unwrap().settle(usage).await.unwrap();
    let status = budget.status(user_id).await.unwrap();
    // Billed input: 2 × 1,200 uncached + 10,000 cache reads at a tenth.
    assert_eq!(status.input_tokens_used, 3400);
    assert_eq!(status.output_tokens_used, 600);
    assert_eq!(status.cache_read_tokens, 10_000);
}

fn tiny_request(max_tokens: u32) -> ascend_core::ai::anthropic::Request {
    ascend_core::ai::anthropic::Request {
        model: "test-model".into(),
        system: "s".into(),
        context: None,
        cache_conversation: false,
        messages: vec![ascend_core::ai::ChatMessage { role: ascend_core::ai::Role::User, content: "hi".into() }],
        max_tokens,
        effort: ascend_core::ai::anthropic::Effort::Low,
        json_schema: None,
    }
}

async fn reserved_output(app: &TestApp, id: uuid::Uuid) -> i64 {
    let rows = app
        .db
        .query_all_raw(Statement::from_sql_and_values(
            sea_orm::DatabaseBackend::Postgres,
            "SELECT COALESCE(SUM(reserved_output_tokens), 0)::bigint AS n FROM ai_usage WHERE user_id = $1",
            [id.into()],
        ))
        .await
        .unwrap();
    rows[0].try_get("", "n").unwrap()
}

#[tokio::test]
async fn a_budget_hold_caps_the_call_at_what_is_left_and_releases_itself() {
    let Some(app) = test_app().await else { return };
    let (cookie, _) = app.register().await;
    let id = user_id(&app, &cookie).await;
    let budget = app.state.coach.budget();
    // The test config allows 1,000 output tokens a day.
    let mut first = tiny_request(800);
    let held = budget.reserve(id, &mut first).await.unwrap();
    assert_eq!(held.output_hold(), 800);

    // 200 left is below the least an 800-token call may start with (a
    // quarter of max_tokens, but never under 256): refused rather than
    // letting a reply be cut off, or the day's budget be overshot.
    assert!(matches!(budget.reserve(id, &mut tiny_request(800)).await, Err(ascend_core::AppError::RateLimited { .. })));

    // The first call used 300; 700 are left, and the next call is capped there.
    held.settle(ascend_core::ai::Usage { output_tokens: 300, ..Default::default() }).await.unwrap();
    let mut third = tiny_request(800);
    let capped = budget.reserve(id, &mut third).await.unwrap();
    assert_eq!(third.max_tokens, 700, "the request itself cannot outspend the day");
    assert_eq!(reserved_output(&app, id).await, 700);

    // An early return drops the hold unsettled: it is released, not leaked.
    drop(capped);
    for _ in 0..50 {
        if reserved_output(&app, id).await == 0 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(reserved_output(&app, id).await, 0);
    assert_eq!(budget.status(id).await.unwrap().output_tokens_used, 300);
}

#[tokio::test]
async fn malformed_json_uses_the_api_error_shape() {
    let Some(app) = test_app().await else { return };
    let req = Request::builder()
        .method("POST")
        .uri("/api/auth/login")
        .header("x-requested-with", "fetch")
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from("{not json"))
        .unwrap();
    let res = app.router.clone().oneshot(req).await.unwrap();
    // Unparseable JSON is a malformed request (400); well-formed JSON with
    // the wrong fields is a validation failure (422).
    assert_eq!(res.status(), StatusCode::BAD_REQUEST);
    let body: Value = serde_json::from_slice(&res.into_body().collect().await.unwrap().to_bytes()).unwrap();
    assert_eq!(body["code"], "bad_request");
    assert!(body["message"].as_str().unwrap().starts_with("invalid request body"));
}

#[tokio::test]
async fn request_ids_are_server_controlled() {
    let Some(app) = test_app().await else { return };
    let send = |id: &'static str| {
        let router = app.router.clone();
        async move {
            let req = Request::builder().uri("/api/healthz").header("x-request-id", id).body(Body::empty()).unwrap();
            router.oneshot(req).await.unwrap().headers()["x-request-id"].to_str().unwrap().to_string()
        }
    };
    let forged = send("<script>alert(1)</script>").await;
    assert_ne!(forged, "<script>alert(1)</script>");
    assert!(uuid::Uuid::parse_str(&forged).is_ok(), "replaced with a fresh UUID");
    let propagated = send("0192f6a4-5b1a-7c3e-9a7b-3d2f1e0c4b5a").await;
    assert_eq!(propagated, "0192f6a4-5b1a-7c3e-9a7b-3d2f1e0c4b5a", "valid UUIDs propagate");
}

async fn user_id(app: &TestApp, cookie: &str) -> uuid::Uuid {
    let me = app.call("GET", "/api/auth/me", None, Some(cookie), false).await;
    me.body["id"].as_str().unwrap().parse().unwrap()
}

async fn count(app: &TestApp, sql: &str, id: uuid::Uuid) -> i64 {
    let rows = app
        .db
        .query_all_raw(Statement::from_sql_and_values(sea_orm::DatabaseBackend::Postgres, sql, [id.into()]))
        .await
        .unwrap();
    rows[0].try_get("", "n").unwrap()
}

fn solo_coding() -> ascend_core::services::interviews::StartInterview {
    use ascend_core::services::interviews::{AssistantMode, InterviewKind, StartInterview};
    StartInterview {
        kind: InterviewKind::Coding,
        assistant_mode: AssistantMode::Solo,
        problem_slug: Some("add-two".into()),
        difficulty: None,
        duration_minutes: Some(30),
        language: Some("python".into()),
    }
}

#[tokio::test]
async fn deleting_an_account_requires_the_password_and_keeps_discussions_readable() {
    let Some(app) = test_app().await else { return };
    let (cookie, _) = app.register().await;
    let id = user_id(&app, &cookie).await;
    let posted = app
        .call(
            "POST",
            "/api/comments",
            Some(json!({"target_kind": "lesson", "target_slug": "basics/intro/hello", "body": "A useful note."})),
            Some(&cookie),
            true,
        )
        .await;
    assert_eq!(posted.status, StatusCode::OK);
    let comment_id = posted.body["id"].as_str().unwrap().to_string();

    let wrong =
        app.call("DELETE", "/api/auth/me", Some(json!({"password": "not-my-password"})), Some(&cookie), true).await;
    // 422, not 401: the session is valid, and a 401 would make the client
    // treat the learner as signed out.
    assert_eq!(wrong.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(count(&app, "SELECT count(*)::bigint AS n FROM users WHERE id = $1", id).await, 1);

    let gone = app
        .call("DELETE", "/api/auth/me", Some(json!({"password": "correct-horse-battery"})), Some(&cookie), true)
        .await;
    assert_eq!(gone.status, StatusCode::OK, "{:?}", gone.body);
    assert_eq!(count(&app, "SELECT count(*)::bigint AS n FROM users WHERE id = $1", id).await, 0);
    assert_eq!(count(&app, "SELECT count(*)::bigint AS n FROM sessions WHERE user_id = $1", id).await, 0);
    let me = app.call("GET", "/api/auth/me", None, Some(&cookie), false).await;
    assert_eq!(me.status, StatusCode::UNAUTHORIZED, "the session died with the account");

    // Other learners' replies keep their context: the comment stays, unattributed.
    let list = app.call("GET", "/api/comments?kind=lesson&slug=basics/intro/hello", None, None, false).await;
    let c = list.body.as_array().unwrap().iter().find(|c| c["id"] == comment_id.as_str()).expect("comment kept");
    assert_eq!(c["author_id"], Value::Null);
    assert_eq!(c["author_name"], "deleted user");
}

#[tokio::test]
async fn concurrent_registrations_for_one_email_yield_one_account_and_conflicts() {
    let Some(app) = test_app().await else { return };
    let email = format!("race-{}@example.com", uuid::Uuid::now_v7());
    let attempts = (0..4).map(|_| {
        let body = json!({"email": email, "password": "correct-horse-battery", "display_name": "Racer"});
        async { app.call("POST", "/api/auth/register", Some(body), None, true).await.status }
    });
    let statuses = futures::future::join_all(attempts).await;
    assert_eq!(statuses.iter().filter(|s| **s == StatusCode::OK).count(), 1, "{statuses:?}");
    assert!(statuses.iter().all(|s| *s == StatusCode::OK || *s == StatusCode::CONFLICT), "{statuses:?}");
}

#[tokio::test]
async fn a_learner_has_at_most_one_active_interview_and_solo_locks_the_coach() {
    let Some(app) = test_app().await else { return };
    let (cookie, _) = app.register().await;
    let id = user_id(&app, &cookie).await;

    // Racing starts (double-click, two tabs) must still leave exactly one active.
    let starts = (0..5).map(|_| app.state.interviews.start(id, solo_coding()));
    let results = futures::future::join_all(starts).await;
    assert!(results.iter().any(|r| r.is_ok()));
    for r in &results {
        if let Err(e) = r {
            assert!(matches!(e, ascend_core::AppError::Conflict(_)), "unexpected error: {e:?}");
        }
    }
    let active = "SELECT count(*)::bigint AS n FROM interviews WHERE user_id = $1 AND status = 'active'";
    assert_eq!(count(&app, active, id).await, 1);

    // A new start replaces the old one rather than stacking.
    app.state.interviews.start(id, solo_coding()).await.unwrap();
    assert_eq!(count(&app, active, id).await, 1);

    // "No AI help" is enforced by the server, not only hidden in the UI.
    let quiz = app.call("POST", "/api/coach/quiz/basics/intro/hello", Some(json!({})), Some(&cookie), true).await;
    assert_eq!(quiz.status, StatusCode::CONFLICT, "{:?}", quiz.body);
    assert!(quiz.body["message"].as_str().unwrap().contains("solo mock interview"));

    // An invalid request must not abandon the interview in progress.
    let mut bad = solo_coding();
    bad.duration_minutes = Some(5);
    assert!(app.state.interviews.start(id, bad).await.is_err());
    assert_eq!(count(&app, active, id).await, 1);
}

#[tokio::test]
async fn a_networking_interview_starts_from_the_networking_bank() {
    use ascend_core::services::interviews::{AssistantMode, InterviewKind, NETWORKING_PROMPTS, StartInterview};
    let Some(app) = test_app().await else { return };
    let (cookie, _) = app.register().await;
    let id = user_id(&app, &cookie).await;

    // The kind is part of the API: it parses (so the request reaches the AI
    // check) where an unknown kind is refused as invalid input.
    let start = |kind: &str| json!({"kind": kind, "assistant_mode": "solo"});
    let networking = app.call("POST", "/api/interviews", Some(start("networking")), Some(&cookie), true).await;
    assert_eq!(networking.status, StatusCode::SERVICE_UNAVAILABLE, "{:?}", networking.body);
    assert_eq!(networking.body["code"], "ai_disabled");
    let unknown = app.call("POST", "/api/interviews", Some(start("networks")), Some(&cookie), true).await;
    assert_eq!(unknown.status, StatusCode::UNPROCESSABLE_ENTITY, "{:?}", unknown.body);

    let prompts = app.call("GET", "/api/interviews/prompts", None, Some(&cookie), false).await;
    assert_eq!(prompts.status, StatusCode::OK);
    assert_eq!(prompts.body["networking"].as_array().unwrap().len(), NETWORKING_PROMPTS.len());

    let started = app
        .state
        .interviews
        .start(
            id,
            StartInterview {
                kind: InterviewKind::Networking,
                assistant_mode: AssistantMode::Solo,
                problem_slug: None,
                difficulty: None,
                duration_minutes: None,
                language: None,
            },
        )
        .await
        .unwrap();
    assert_eq!(started.kind, "networking");
    assert_eq!(started.duration_minutes, 45, "the default time box");
    let slug = started.problem_slug.as_deref().expect("the prompt id is recorded");
    let (_, text) = NETWORKING_PROMPTS.iter().find(|(s, _)| *s == slug).expect("a networking prompt");
    assert_eq!(started.prompt, *text);
    let listed = app.call("GET", "/api/interviews", None, Some(&cookie), false).await;
    assert_eq!(listed.body[0]["kind"], "networking");
}

#[tokio::test]
async fn activity_counts_toward_the_streak_and_is_recorded_once_per_day() {
    let Some(app) = test_app().await else { return };
    let (cookie, _) = app.register().await;
    let id = user_id(&app, &cookie).await;
    let before = app.call("GET", "/api/progress", None, Some(&cookie), false).await;
    assert_eq!(before.body["streak_days"], 0);

    for _ in 0..2 {
        let done = app
            .call(
                "PUT",
                "/api/progress/lessons/basics/intro/hello",
                Some(json!({"status": "completed"})),
                Some(&cookie),
                true,
            )
            .await;
        assert_eq!(done.status, StatusCode::OK);
    }
    assert_eq!(count(&app, "SELECT count(*)::bigint AS n FROM activity_days WHERE user_id = $1", id).await, 1);
    let after = app.call("GET", "/api/progress", None, Some(&cookie), false).await;
    assert_eq!(after.body["streak_days"], 1);
    assert!(after.body["xp"].as_u64().unwrap() > 0);
}

#[tokio::test]
async fn a_day_of_learning_is_the_learners_own_day() {
    let Some(app) = test_app().await else { return };
    // Kiritimati (UTC+14) and Pago Pago (UTC-11) are 25 hours apart, so at
    // any instant their calendar dates differ.
    let (east, _) = app.register().await;
    let (west, _) = app.register().await;
    for (cookie, tz) in [(&east, "Pacific/Kiritimati"), (&west, "Pacific/Pago_Pago")] {
        let r = app.call("PATCH", "/api/auth/me", Some(json!({"timezone": tz})), Some(cookie), true).await;
        assert_eq!(r.status, StatusCode::OK, "{:?}", r.body);
        assert_eq!(r.body["timezone"], tz);
        let done = app
            .call(
                "PUT",
                "/api/progress/lessons/basics/intro/hello",
                Some(json!({"status": "completed"})),
                Some(cookie),
                true,
            )
            .await;
        assert_eq!(done.status, StatusCode::OK);
        let progress = app.call("GET", "/api/progress", None, Some(cookie), false).await;
        assert_eq!(progress.body["streak_days"], 1, "{tz}");
    }
    let db = &app.db;
    let day = |id: uuid::Uuid| async move {
        let rows = db
            .query_all_raw(Statement::from_sql_and_values(
                sea_orm::DatabaseBackend::Postgres,
                "SELECT day FROM activity_days WHERE user_id = $1",
                [id.into()],
            ))
            .await
            .unwrap();
        assert_eq!(rows.len(), 1);
        rows[0].try_get::<chrono::NaiveDate>("", "day").unwrap()
    };
    let (east_id, west_id) = (user_id(&app, &east).await, user_id(&app, &west).await);
    let (east_day, west_day) = (day(east_id).await, day(west_id).await);
    assert!(east_day > west_day, "east {east_day} should be ahead of west {west_day}");
    let utc = chrono::Utc::now().date_naive();
    assert!(east_day >= utc && west_day <= utc);
}

#[tokio::test]
async fn time_zones_are_validated() {
    let Some(app) = test_app().await else { return };
    let (cookie, _) = app.register().await;
    for bad in ["Mars/Olympus_Mons", "'; DROP TABLE users; --", ""] {
        let r = app.call("PATCH", "/api/auth/me", Some(json!({"timezone": bad})), Some(&cookie), true).await;
        assert_eq!(r.status, StatusCode::UNPROCESSABLE_ENTITY, "{bad}: {:?}", r.body);
    }
    // Sign-up never fails over a zone: an unknown one is dropped.
    let email = format!("t-{}@example.com", uuid::Uuid::now_v7());
    let body =
        json!({"email": email, "password": "correct-horse-battery", "display_name": "T", "timezone": "Nowhere/Land"});
    let r = app.call("POST", "/api/auth/register", Some(body), None, true).await;
    assert_eq!(r.status, StatusCode::OK, "{:?}", r.body);
    assert_eq!(r.body["timezone"], Value::Null);
    let email = format!("t-{}@example.com", uuid::Uuid::now_v7());
    let body =
        json!({"email": email, "password": "correct-horse-battery", "display_name": "T", "timezone": "Asia/Kolkata"});
    let r = app.call("POST", "/api/auth/register", Some(body), None, true).await;
    assert_eq!(r.body["timezone"], "Asia/Kolkata");
}

#[tokio::test]
async fn throttled_responses_say_when_to_retry() {
    let Some(app) = test_app().await else { return };
    // Repeated guesses at one account are throttled per account, whatever
    // the source address.
    let body = json!({"email": "nobody@example.com", "password": "wrong-password-123"});
    let mut throttled = None;
    for _ in 0..15 {
        let r = app.call("POST", "/api/auth/login", Some(body.clone()), None, true).await;
        if r.status == StatusCode::TOO_MANY_REQUESTS {
            throttled = Some(r);
            break;
        }
    }
    let r = throttled.expect("repeated logins to one account are throttled");
    let secs: u64 = r.headers["retry-after"].to_str().unwrap().parse().unwrap();
    assert!((1..=60).contains(&secs), "retry-after {secs}");
    assert_eq!(r.body["code"], "rate_limited");
    // Case and whitespace do not buy a fresh allowance.
    let variant = json!({"email": "  NoBody@Example.com ", "password": "wrong-password-123"});
    assert_eq!(
        app.call("POST", "/api/auth/login", Some(variant), None, true).await.status,
        StatusCode::TOO_MANY_REQUESTS
    );
    // Another account from the same address is unaffected.
    let other = json!({"email": "somebody-else@example.com", "password": "wrong-password-123"});
    assert_eq!(
        app.call("POST", "/api/auth/login", Some(other), None, true).await.status,
        StatusCode::UNPROCESSABLE_ENTITY
    );
}

#[tokio::test]
async fn content_etag_revalidates_and_names_the_build() {
    let Some(app) = test_app().await else { return };
    let r = app.call("GET", "/api/curriculum", None, None, false).await;
    let etag = r.headers[header::ETAG].to_str().unwrap().to_string();
    assert_eq!(etag, &*app.state.content_etag);
    assert_ne!(etag, format!("\"{}\"", app.state.curriculum.version), "the build is part of the validator");
    let ready = app.call("GET", "/api/readyz", None, None, false).await;
    assert_eq!(ready.body["build"], ascend_api::build_info::BUILD_ID);
}

#[tokio::test]
async fn ai_throttling_is_per_session_and_only_for_model_calls() {
    let Some(app) = test_app().await else { return };
    let (alice, _) = app.register().await;
    let (bob, _) = app.register().await;
    // Reading history is ordinary traffic, not an AI call.
    for _ in 0..25 {
        let r = app.call("GET", "/api/coach/conversations", None, Some(&alice), false).await;
        assert_eq!(r.status, StatusCode::OK);
    }
    // Model calls: without an API key they fail with 503 after the limiter,
    // so a 429 can only come from the limiter itself.
    let quiz = |cookie: String| {
        let app = &app;
        async move { app.call("POST", "/api/coach/quiz/basics/intro/hello", Some(json!({})), Some(&cookie), true).await }
    };
    let mut throttled = false;
    for _ in 0..25 {
        let r = quiz(alice.clone()).await;
        if r.status == StatusCode::TOO_MANY_REQUESTS {
            throttled = true;
            break;
        }
        assert_eq!(r.status, StatusCode::SERVICE_UNAVAILABLE);
    }
    assert!(throttled, "one session is throttled after its per-minute allowance");
    // Same IP, different learner: unaffected.
    assert_eq!(quiz(bob).await.status, StatusCode::SERVICE_UNAVAILABLE);
}

#[tokio::test]
async fn cache_writes_count_against_the_input_budget_and_the_refusal_says_when_to_retry() {
    let Some(app) = test_app().await else { return };
    let (cookie, _) = app.register().await;
    let id = user_id(&app, &cookie).await;
    let budget = app.state.coach.budget();
    let hold = budget.reserve(id, &mut tiny_request(50)).await.unwrap();
    // 90k cache-write tokens bill as 112.5k input tokens: over the 100k test limit
    // even though "uncached input" is zero.
    let usage = ascend_core::ai::Usage { cache_creation_input_tokens: 90_000, output_tokens: 10, ..Default::default() };
    hold.settle(usage).await.unwrap();
    match budget.reserve(id, &mut tiny_request(50)).await {
        Err(ascend_core::AppError::RateLimited { retry_after_secs: Some(secs), .. }) => {
            assert!((1..=86_400).contains(&secs), "retry at the next UTC midnight, got {secs}")
        }
        other => panic!("expected the budget to refuse with a retry time, got {other:?}"),
    }
    assert_eq!(budget.status(id).await.unwrap().input_tokens_used, 112_500);
}

#[tokio::test]
async fn transcripts_freeze_when_an_interview_ends_and_appends_never_lose_entries() {
    use ascend_core::services::interviews::{InterviewService, TranscriptEntry};
    let Some(app) = test_app().await else { return };
    let (cookie, _) = app.register().await;
    let id = user_id(&app, &cookie).await;
    let interview = app.state.interviews.start(id, solo_coding()).await.unwrap();
    let entry =
        |n: usize| TranscriptEntry { role: "candidate".into(), content: format!("turn {n}"), at: chrono::Utc::now() };

    // Concurrent appends (a reply persisting while the learner types) are
    // each applied exactly once: no read-modify-write lost updates.
    let appends = (0..20).map(|n| app.state.interviews.append_transcript(interview.clone(), vec![entry(n)], None));
    for r in futures::future::join_all(appends).await {
        r.unwrap();
    }
    let current = app.state.interviews.get(id, interview.id).await.unwrap();
    assert_eq!(InterviewService::transcript(&current).len(), 20);

    // Exactly one of two racing "finish" calls wins.
    let finishes =
        (0..2).map(|_| app.state.interviews.finish(current.clone(), json!({"summary": "ok"}), 3, "completed"));
    let results = futures::future::join_all(finishes).await;
    assert_eq!(results.iter().filter(|r| r.is_ok()).count(), 1);
    assert!(results.iter().any(|r| matches!(r, Err(ascend_core::AppError::Conflict(_)))));

    // A reply that arrives after the end cannot change what was graded.
    let late = app.state.interviews.append_transcript(current.clone(), vec![entry(99)], None).await;
    assert!(matches!(late, Err(ascend_core::AppError::Conflict(_))), "{late:?}");
    let ended = app.state.interviews.get(id, interview.id).await.unwrap();
    assert_eq!(InterviewService::transcript(&ended).len(), 20);
}

#[tokio::test]
async fn grading_freezes_the_transcript_and_a_failed_grade_reopens_the_interview() {
    use ascend_core::services::interviews::{InterviewService, TranscriptEntry};
    let Some(app) = test_app().await else { return };
    let (cookie, _) = app.register().await;
    let id = user_id(&app, &cookie).await;
    let started = app.state.interviews.start(id, solo_coding()).await.unwrap();
    let entry =
        |text: &str| TranscriptEntry { role: "interviewer".into(), content: text.into(), at: chrono::Utc::now() };
    let before = app.state.interviews.append_transcript(started.clone(), vec![entry("first")], None).await.unwrap();

    // The learner clicks "finish": the transcript is frozen with the final code.
    let frozen = app.state.interviews.begin_grading(before.clone(), Some("def f(): pass".into())).await.unwrap();
    assert_eq!(frozen.status, "grading");
    assert_eq!(frozen.final_code.as_deref(), Some("def f(): pass"));

    // An interviewer reply still streaming lands now: refused, not appended.
    let late = app.state.interviews.append_transcript(before.clone(), vec![entry("late")], None).await;
    assert!(matches!(&late, Err(ascend_core::AppError::Conflict(m)) if m.contains("being graded")), "{late:?}");
    // A second click while grading is refused too.
    assert!(matches!(
        app.state.interviews.begin_grading(frozen.clone(), None).await,
        Err(ascend_core::AppError::Conflict(_))
    ));
    // The solo lock still holds while the grade is pending.
    assert!(app.state.interviews.has_active_solo(id).await.unwrap());

    // Grading fails (say the model is unavailable): the interview reopens.
    app.state.interviews.resume_after_failed_grading(frozen.id).await.unwrap();
    let reopened = app.state.interviews.get(id, frozen.id).await.unwrap();
    assert_eq!(reopened.status, "active");
    assert_eq!(InterviewService::transcript(&reopened).len(), 1, "nothing was lost or added");

    // Retry succeeds, and the stored grade matches the frozen transcript.
    let frozen = app.state.interviews.begin_grading(reopened, None).await.unwrap();
    let done = app.state.interviews.finish(frozen, json!({"summary": "ok"}), 70, "completed").await.unwrap();
    assert_eq!(done.status, "completed");
    assert_eq!(InterviewService::transcript(&done).len(), 1);
}

#[tokio::test]
async fn an_abandoned_solo_interview_releases_the_coach_and_a_dead_grade_can_be_retried() {
    let Some(app) = test_app().await else { return };
    let (cookie, _) = app.register().await;
    let id = user_id(&app, &cookie).await;
    let interview = app.state.interviews.start(id, solo_coding()).await.unwrap();
    assert!(app.state.interviews.has_active_solo(id).await.unwrap());

    // A tab closed mid-interview must not lock the coach forever: past the
    // time box (30 minutes here) plus the 15-minute grace, the lock lifts.
    let backdate = |sql: String| app.db.execute_raw(Statement::from_string(sea_orm::DatabaseBackend::Postgres, sql));
    backdate(format!("UPDATE interviews SET started_at = now() - interval '44 minutes' WHERE id = '{}'", interview.id))
        .await
        .unwrap();
    assert!(app.state.interviews.has_active_solo(id).await.unwrap(), "still inside the grace period");
    backdate(format!("UPDATE interviews SET started_at = now() - interval '46 minutes' WHERE id = '{}'", interview.id))
        .await
        .unwrap();
    assert!(!app.state.interviews.has_active_solo(id).await.unwrap(), "past time box plus grace");

    // A grade whose request died (deploy, crash) is stuck in `grading`. A
    // second "finish" is refused while it could still be running…
    let grading = app.state.interviews.begin_grading(interview.clone(), None).await.unwrap();
    assert!(matches!(
        app.state.interviews.begin_grading(grading.clone(), None).await,
        Err(ascend_core::AppError::Conflict(_))
    ));
    // …and accepted once it is older than five minutes.
    backdate(format!("UPDATE interviews SET updated_at = now() - interval '6 minutes' WHERE id = '{}'", interview.id))
        .await
        .unwrap();
    let retried = app.state.interviews.begin_grading(grading, None).await.unwrap();
    assert_eq!(retried.status, "grading");
    let done = app.state.interviews.finish(retried, json!({"summary": "ok"}), 60, "completed").await.unwrap();
    assert_eq!(done.status, "completed");
}

/// Every Set-Cookie value (name=value only) the response carried.
fn cookies(res: &Res) -> Vec<String> {
    res.headers
        .get_all(header::SET_COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .map(|v| v.split(';').next().unwrap().to_string())
        .collect()
}

#[tokio::test]
async fn an_idle_session_is_signed_out() {
    let Some(app) = test_app().await else { return };
    let (cookie, _) = app.register().await;
    assert_eq!(app.call("GET", "/api/auth/me", None, Some(&cookie), false).await.status, StatusCode::OK);
    let id = user_id(&app, &cookie).await;
    // The test config signs out after 30 minutes idle.
    app.db
        .execute_raw(Statement::from_sql_and_values(
            sea_orm::DatabaseBackend::Postgres,
            "UPDATE sessions SET last_seen_at = now() - interval '31 minutes' WHERE user_id = $1",
            [id.into()],
        ))
        .await
        .unwrap();
    assert_eq!(app.call("GET", "/api/auth/me", None, Some(&cookie), false).await.status, StatusCode::UNAUTHORIZED);
    assert_eq!(count(&app, "SELECT count(*)::bigint AS n FROM sessions WHERE user_id = $1", id).await, 0);
}

#[tokio::test]
async fn an_attacker_cannot_lock_the_owner_out_of_a_known_device() {
    let Some(app) = test_app().await else { return };
    let email = format!("owner-{}@example.com", uuid::Uuid::now_v7());
    let reg = app
        .call(
            "POST",
            "/api/auth/register",
            Some(json!({"email": email, "password": "correct-horse-battery", "display_name": "Owner"})),
            None,
            true,
        )
        .await;
    assert_eq!(reg.status, StatusCode::OK);
    let device = cookies(&reg).into_iter().find(|c| c.starts_with("ascend_device=")).expect("device cookie");

    // Someone who knows the email burns the unknown-device allowance.
    let guess = json!({"email": email, "password": "wrong-password-123"});
    let mut refused = false;
    for _ in 0..15 {
        if app.call("POST", "/api/auth/login", Some(guess.clone()), None, true).await.status
            == StatusCode::TOO_MANY_REQUESTS
        {
            refused = true;
            break;
        }
    }
    assert!(refused, "unknown devices are throttled per account");
    // A forged device cookie is just another unknown device.
    let forged = format!("ascend_device={}", "A".repeat(43));
    let r = app.call("POST", "/api/auth/login", Some(guess), Some(&forged), true).await;
    assert_eq!(r.status, StatusCode::TOO_MANY_REQUESTS);

    // The owner, on the browser they signed up with, is unaffected.
    let own = json!({"email": email, "password": "correct-horse-battery"});
    let r = app.call("POST", "/api/auth/login", Some(own), Some(&device), true).await;
    assert_eq!(r.status, StatusCode::OK, "{:?}", r.body);
}

#[tokio::test]
async fn replicas_share_the_security_limits() {
    let (Some(a), Some(b)) = (test_app().await, test_app().await) else { return };
    // Two app instances over one database stand in for two replicas: each
    // has its own process memory and its own client address.
    let guess =
        json!({"email": format!("shared-{}@example.com", uuid::Uuid::now_v7()), "password": "wrong-password-123"});
    for _ in 0..10 {
        let r = a.call("POST", "/api/auth/login", Some(guess.clone()), None, true).await;
        assert_ne!(r.status, StatusCode::TOO_MANY_REQUESTS);
    }
    let r = b.call("POST", "/api/auth/login", Some(guess), None, true).await;
    assert_eq!(r.status, StatusCode::TOO_MANY_REQUESTS, "the second replica sees the first one's attempts");
    let secs: u64 = r.headers["retry-after"].to_str().unwrap().parse().unwrap();
    assert!((1..=60).contains(&secs), "retry-after {secs}");
}

/// The fixture curriculum has one core track (`basics`, one lesson) and one
/// elective (`lang`, two lessons in `lang/syntax`).
#[tokio::test]
async fn elective_tracks_stay_off_the_roadmap_until_a_learner_enrols() {
    let Some(app) = test_app().await else { return };
    let elective =
        |r: &Res| r.body["electives"].as_array().unwrap().iter().find(|e| e["track_slug"] == "lang").cloned();

    // The catalogue marks the elective, outside the phases.
    let c = app.call("GET", "/api/curriculum", None, None, false).await;
    let tracks = c.body["tracks"].as_array().unwrap();
    let lang = tracks.iter().find(|t| t["slug"] == "lang").unwrap();
    assert_eq!((lang["elective"].as_bool(), lang["phase"].is_null()), (Some(true), true));
    let basics = tracks.iter().find(|t| t["slug"] == "basics").unwrap();
    assert_eq!((basics["elective"].as_bool(), basics["phase"].as_u64()), (Some(false), Some(1)));
    let t = app.call("GET", "/api/curriculum/tracks/lang", None, None, false).await;
    assert_eq!((t.status, t.body["elective"].as_bool()), (StatusCode::OK, Some(true)));
    // Finishing the core path does not lead into the elective.
    let hello = app.call("GET", "/api/lessons/basics/intro/hello", None, None, false).await;
    assert!(hello.body["next"].is_null(), "{}", hello.body["next"]);

    // Anonymous: listed, not enrolled, and nowhere else on the roadmap.
    let r = app.call("GET", "/api/roadmap", None, None, false).await;
    assert_eq!(r.status, StatusCode::OK);
    let e = elective(&r).expect("elective listed");
    assert_eq!((e["enrolled"].as_bool(), e["next_lesson"].is_null()), (Some(false), true));
    assert_eq!(
        (e["lesson_count"].as_u64(), e["completed"].as_u64(), e["icon"].as_str()),
        (Some(2), Some(0), Some("code"))
    );
    assert_eq!(e["modules"][0]["slug"], "lang/syntax");
    assert!(!r.body["phases"].to_string().contains("lang/"), "{}", r.body["phases"]);
    assert_eq!(r.body["next_lesson"]["slug"], "basics/intro/hello");
    let core_hours = r.body["remaining_hours"].as_f64().unwrap();
    assert!(core_hours < 0.3, "only the core lesson's ten minutes count: {core_hours}");

    // Enrolling needs an account, and an elective by that name.
    let enrol = |cookie: Option<String>, track: &str, enrolled: bool| {
        let (app, path) = (&app, format!("/api/electives/{track}"));
        async move { app.call("PUT", &path, Some(json!({ "enrolled": enrolled })), cookie.as_deref(), true).await }
    };
    assert_eq!(enrol(None, "lang", true).await.status, StatusCode::UNAUTHORIZED);
    let (cookie, _) = app.register().await;
    let me = Some(cookie.clone());
    let id = user_id(&app, &cookie).await;
    let r = app.call("GET", "/api/roadmap", None, Some(&cookie), false).await;
    assert_eq!(elective(&r).unwrap()["enrolled"], false, "a new learner is not enrolled");
    for (track, why) in [("basics", "a core track"), ("nope", "an unknown track")] {
        let r = enrol(me.clone(), track, true).await;
        assert_eq!((r.status, r.body["code"].as_str()), (StatusCode::NOT_FOUND, Some("not_found")), "{why}");
    }
    let rows = "SELECT count(*)::bigint AS n FROM track_enrolments WHERE user_id = $1";
    assert_eq!(count(&app, rows, id).await, 0);

    // Enrol, twice: one row, and the elective has a next lesson of its own.
    for _ in 0..2 {
        let r = enrol(me.clone(), "lang", true).await;
        assert_eq!((r.status, &r.body), (StatusCode::OK, &json!({ "ok": true })));
    }
    assert_eq!(count(&app, rows, id).await, 1);
    let r = app.call("GET", "/api/roadmap", None, Some(&cookie), false).await;
    let e = elective(&r).unwrap();
    assert_eq!(e["enrolled"], true);
    assert_eq!(e["next_lesson"]["slug"], "lang/syntax/variables");
    assert_eq!(r.body["next_lesson"]["slug"], "basics/intro/hello", "the core path is unchanged");
    assert_eq!(r.body["remaining_hours"].as_f64(), Some(core_hours));

    // Progress in the elective moves its next lesson, not the roadmap's.
    let done = app
        .call(
            "PUT",
            "/api/progress/lessons/lang/syntax/variables",
            Some(json!({"status": "completed"})),
            Some(&cookie),
            true,
        )
        .await;
    assert_eq!(done.status, StatusCode::OK);
    let r = app.call("GET", "/api/roadmap", None, Some(&cookie), false).await;
    let e = elective(&r).unwrap();
    assert_eq!((e["completed"].as_u64(), e["next_lesson"]["slug"].as_str()), (Some(1), Some("lang/syntax/loops")));
    assert_eq!(r.body["next_lesson"]["slug"], "basics/intro/hello");

    // Leave, twice: no row, no next lesson, progress kept.
    for _ in 0..2 {
        assert_eq!(enrol(me.clone(), "lang", false).await.status, StatusCode::OK);
    }
    assert_eq!(count(&app, rows, id).await, 0);
    let r = app.call("GET", "/api/roadmap", None, Some(&cookie), false).await;
    let e = elective(&r).unwrap();
    assert_eq!(
        (e["enrolled"].as_bool(), e["next_lesson"].is_null(), e["completed"].as_u64()),
        (Some(false), true, Some(1))
    );

    // Admins see the enrolment with the account; deleting the account removes it.
    assert_eq!(enrol(me.clone(), "lang", true).await.status, StatusCode::OK);
    assert_eq!(app.state.admin.user(id).await.unwrap().electives, ["lang"]);
    let gone = app
        .call("DELETE", "/api/auth/me", Some(json!({"password": "correct-horse-battery"})), Some(&cookie), true)
        .await;
    assert_eq!(gone.status, StatusCode::OK, "{:?}", gone.body);
    assert_eq!(count(&app, rows, id).await, 0);
}

/// An elective's lessons count toward the learner's totals, and its next
/// lesson joins the daily plan, only while they are enrolled in it.
#[tokio::test]
async fn enrolled_electives_count_toward_lesson_totals_and_the_daily_plan() {
    let Some(app) = test_app().await else { return };
    let (cookie, _) = app.register().await;
    let get = |path: &'static str| app.call("GET", path, None, Some(&cookie), false);
    let complete = |lesson: &'static str| {
        let path = format!("/api/progress/lessons/{lesson}");
        let (app, cookie) = (&app, &cookie);
        async move { app.call("PUT", &path, Some(json!({"status": "completed"})), Some(cookie), true).await }
    };
    let enrol = |enrolled: bool| {
        app.call("PUT", "/api/electives/lang", Some(json!({ "enrolled": enrolled })), Some(&cookie), true)
    };
    let totals = |r: &Res| (r.body["lessons_completed"].as_u64(), r.body["lessons_total"].as_u64());
    let lang = |r: &Res| r.body["per_track"].as_array().unwrap().iter().find(|t| t["track_slug"] == "lang").cloned();

    // Not enrolled: only the core lesson counts, even with an elective
    // lesson finished; the track's own progress still shows it.
    assert_eq!(complete("lang/syntax/variables").await.status, StatusCode::OK);
    let p = get("/api/progress").await;
    assert_eq!(totals(&p), (Some(0), Some(1)));
    assert_eq!(lang(&p).unwrap()["completed"], 1);
    let d = get("/api/daily").await;
    assert_eq!(d.status, StatusCode::OK, "{:?}", d.body);
    assert_eq!(d.body["electives"], json!([]));
    assert_eq!(d.body["lesson"]["slug"], "basics/intro/hello");
    let lessons_1 = d.body["badges"].as_array().unwrap().iter().find(|b| b["id"] == "lessons-1").cloned().unwrap();
    assert!(lessons_1["earned_at"].is_string(), "every finished lesson counts toward the lesson badges");

    // Enrolled: the elective's lessons count, and its next lesson is offered
    // next to the core one.
    assert_eq!(enrol(true).await.status, StatusCode::OK);
    assert_eq!(totals(&get("/api/progress").await), (Some(1), Some(3)));
    let d = get("/api/daily").await;
    assert_eq!(
        d.body["electives"],
        json!([{
            "track_slug": "lang", "track_title": "A Language",
            "slug": "lang/syntax/loops", "title": "Loops", "module_title": "Syntax", "minutes": 20,
            "continue_at": null, "sections_reached": 0, "sections_total": 1, "minutes_left": 20,
            "next_section_minutes": 1, "done": true,
        }])
    );
    assert_eq!(d.body["lesson"]["slug"], "basics/intro/hello", "the core lesson is unchanged");

    // A finished elective has nothing left to offer.
    assert_eq!(complete("lang/syntax/loops").await.status, StatusCode::OK);
    assert_eq!(totals(&get("/api/progress").await), (Some(2), Some(3)));
    assert_eq!(get("/api/daily").await.body["electives"], json!([]));

    // Leaving takes the track out of the totals again; its progress stays.
    assert_eq!(enrol(false).await.status, StatusCode::OK);
    let p = get("/api/progress").await;
    assert_eq!(totals(&p), (Some(0), Some(1)));
    assert_eq!(lang(&p).unwrap()["completed"], 2);
}

async fn exec(app: &TestApp, sql: &str, id: uuid::Uuid) {
    app.db
        .execute_raw(Statement::from_sql_and_values(sea_orm::DatabaseBackend::Postgres, sql, [id.into()]))
        .await
        .unwrap();
}

#[tokio::test]
async fn the_daily_plan_offers_review_questions_a_problem_and_a_lesson() {
    let Some(app) = test_app().await else { return };
    let (cookie, _) = app.register().await;
    let plan = app.call("GET", "/api/daily", None, Some(&cookie), false).await;
    assert_eq!(plan.status, StatusCode::OK, "{:?}", plan.body);
    assert_eq!(plan.body["goal_minutes"], 15);
    assert_eq!(plan.body["minutes"], 0);
    assert_eq!(plan.body["review"], json!({"done": 0, "remaining": 0}), "nothing studied, nothing to review");
    assert_eq!(plan.body["lesson"]["slug"], "basics/intro/hello");
    assert_eq!(plan.body["code"]["slug"], "add-two");
    assert_eq!(plan.body["code"]["attempted"], false);
    assert_eq!(plan.body["streak"]["days"], 0);
    assert!(plan.body["badges"].as_array().unwrap().iter().all(|b| b["earned_at"].is_null()));

    // A finished lesson puts its quiz questions into the review.
    let done = app
        .call(
            "PUT",
            "/api/progress/lessons/basics/intro/hello",
            Some(json!({"status": "completed"})),
            Some(&cookie),
            true,
        )
        .await;
    assert_eq!(done.status, StatusCode::OK);
    let review = app.call("GET", "/api/daily/review", None, Some(&cookie), false).await;
    let questions = review.body["questions"].as_array().unwrap();
    assert_eq!(questions.len(), 2);
    assert_eq!(questions[0]["id"], "basics/intro/hello#1");
    assert_eq!(questions[0]["new"], true);
    assert!(questions[0].get("answer").is_none(), "answers are not served before grading");

    let today: chrono::NaiveDate = plan.body["day"].as_str().unwrap().parse().unwrap();
    let answer = |question: &'static str, chosen: usize| {
        app.call(
            "POST",
            "/api/daily/review/answer",
            Some(json!({"question": question, "chosen": chosen})),
            Some(&cookie),
            true,
        )
    };
    let right = answer("basics/intro/hello#1", 1).await;
    assert_eq!(right.status, StatusCode::OK, "{:?}", right.body);
    assert_eq!(right.body["correct"], true);
    assert_eq!(right.body["due"], (today + chrono::Days::new(2)).to_string(), "a new question starts in box 2");
    let wrong = answer("basics/intro/hello#2", 0).await;
    assert_eq!(wrong.body["correct"], false);
    assert_eq!(wrong.body["answer"], 1);
    assert_eq!(wrong.body["due"], (today + chrono::Days::new(1)).to_string(), "a miss comes back tomorrow");
    assert_eq!(answer("basics/intro/hello#1", 1).await.status, StatusCode::UNPROCESSABLE_ENTITY, "not due again today");
    assert_eq!(answer("basics/intro/hello#9", 0).await.status, StatusCode::NOT_FOUND);

    let plan = app.call("GET", "/api/daily", None, Some(&cookie), false).await;
    assert_eq!(plan.body["review"], json!({"done": 2, "remaining": 0}));
    assert_eq!(plan.body["streak"]["days"], 1);
    assert_eq!(plan.body["lesson"], Value::Null, "the only lesson is finished");
    let badge =
        |body: &Value, id: &str| body["badges"].as_array().unwrap().iter().find(|b| b["id"] == id).cloned().unwrap();
    assert_eq!(badge(&plan.body, "lessons-1")["new"], true);
    assert!(badge(&plan.body, "streak-3")["earned_at"].is_null());
    let day = &plan.body["calendar"][0];
    assert_eq!((&day["day"], &day["active"], &day["goal_met"]), (&plan.body["day"], &json!(true), &json!(false)));
    let again = app.call("GET", "/api/daily", None, Some(&cookie), false).await;
    assert_eq!(badge(&again.body, "lessons-1")["new"], false, "a badge is new once");
    assert!(badge(&again.body, "lessons-1")["earned_at"].is_string());

    // The missed question is tomorrow's review.
    let id = user_id(&app, &cookie).await;
    exec(&app, "UPDATE review_items SET due = due - 1 WHERE user_id = $1", id).await;
    exec(&app, "UPDATE study_days SET reviewed = 0 WHERE user_id = $1", id).await;
    let review = app.call("GET", "/api/daily/review", None, Some(&cookie), false).await;
    let questions = review.body["questions"].as_array().unwrap();
    assert_eq!(questions.len(), 1);
    assert_eq!((&questions[0]["id"], &questions[0]["new"]), (&json!("basics/intro/hello#2"), &json!(false)));

    // Eight answers a day: the ninth is refused, and nothing is rescheduled.
    exec(&app, "UPDATE study_days SET reviewed = 8 WHERE user_id = $1", id).await;
    let ninth = answer("basics/intro/hello#2", 1).await;
    assert_eq!(ninth.status, StatusCode::UNPROCESSABLE_ENTITY, "{:?}", ninth.body);
    assert!(ninth.body["message"].as_str().unwrap().contains("today's review is finished"), "{:?}", ninth.body);
    exec(&app, "UPDATE study_days SET reviewed = 7 WHERE user_id = $1", id).await;
    assert_eq!(answer("basics/intro/hello#2", 1).await.status, StatusCode::OK, "the eighth still counts");
    let plan = app.call("GET", "/api/daily", None, Some(&cookie), false).await;
    assert_eq!(plan.body["review"], json!({"done": 8, "remaining": 0}));
}

#[tokio::test]
async fn new_review_questions_are_capped_for_the_whole_day() {
    let Some(app) = test_app().await else { return };
    let (cookie, _) = app.register().await;
    let id = user_id(&app, &cookie).await;
    app.call(
        "PUT",
        "/api/progress/lessons/basics/intro/hello",
        Some(json!({"status": "completed"})),
        Some(&cookie),
        true,
    )
    .await;
    let answer = |question: &'static str| {
        app.call(
            "POST",
            "/api/daily/review/answer",
            Some(json!({"question": question, "chosen": 1})),
            Some(&cookie),
            true,
        )
    };
    assert_eq!(answer("basics/intro/hello#1").await.status, StatusCode::OK);
    assert_eq!(answer("basics/intro/hello#2").await.status, StatusCode::OK);

    // As if the lesson had more questions than the two already asked: with
    // their schedule gone, both are unscheduled again. The lesson has given
    // its two new questions for today, so the review stays finished.
    exec(&app, "DELETE FROM review_items WHERE user_id = $1", id).await;
    let plan = app.call("GET", "/api/daily", None, Some(&cookie), false).await;
    assert_eq!(plan.body["review"], json!({"done": 2, "remaining": 0}), "two per lesson a day, across reads");
    let review = app.call("GET", "/api/daily/review", None, Some(&cookie), false).await;
    assert_eq!(review.body["questions"], json!([]));
    let refused = answer("basics/intro/hello#1").await;
    assert_eq!(refused.status, StatusCode::UNPROCESSABLE_ENTITY, "posting the id directly does not get round it");
    assert!(
        refused.body["message"].as_str().unwrap().contains("no more new review questions today"),
        "{:?}",
        refused.body
    );

    // Five new a day from all lessons together.
    exec(
        &app,
        "UPDATE study_days SET introduced = '[\"x#1\", \"x#2\", \"y#1\", \"y#2\", \"z#1\"]' WHERE user_id = $1",
        id,
    )
    .await;
    let plan = app.call("GET", "/api/daily", None, Some(&cookie), false).await;
    assert_eq!(plan.body["review"]["remaining"], 0);
    exec(&app, "UPDATE study_days SET introduced = '[\"x#1\"]' WHERE user_id = $1", id).await;
    let review = app.call("GET", "/api/daily/review", None, Some(&cookie), false).await;
    assert_eq!(review.body["questions"].as_array().unwrap().len(), 2, "room again: the cap is what held them back");
}

#[tokio::test]
async fn a_new_review_question_answered_twice_at_once_counts_once() {
    let Some(app) = test_app().await else { return };
    let (cookie, _) = app.register().await;
    let id = user_id(&app, &cookie).await;
    let answer = || {
        app.call(
            "POST",
            "/api/daily/review/answer",
            Some(json!({"question": "basics/intro/hello#1", "chosen": 1})),
            Some(&cookie),
            true,
        )
    };
    let (a, b) = tokio::join!(answer(), answer());
    let mut statuses = [a.status, b.status];
    statuses.sort();
    assert_eq!(statuses, [StatusCode::OK, StatusCode::UNPROCESSABLE_ENTITY], "{:?} {:?}", a.body, b.body);
    let refused = if a.status == StatusCode::OK { &b } else { &a };
    assert!(refused.body["message"].as_str().unwrap().contains("not due yet"), "{:?}", refused.body);
    let row = app
        .db
        .query_one_raw(Statement::from_sql_and_values(
            sea_orm::DatabaseBackend::Postgres,
            "SELECT reviewed, introduced FROM study_days WHERE user_id = $1",
            [id.into()],
        ))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(row.try_get::<i16>("", "reviewed").unwrap(), 1);
    assert_eq!(row.try_get::<Value>("", "introduced").unwrap(), json!(["basics/intro/hello#1"]));
}

#[tokio::test]
async fn study_minutes_count_once_a_minute_toward_the_daily_goal() {
    let Some(app) = test_app().await else { return };
    let (cookie, _) = app.register().await;
    let id = user_id(&app, &cookie).await;
    assert_eq!(app.call("POST", "/api/daily/beat", None, Some(&cookie), false).await.status, StatusCode::FORBIDDEN);
    let set = app.call("PATCH", "/api/auth/me", Some(json!({"daily_minutes": 5})), Some(&cookie), true).await;
    assert_eq!(set.body["daily_minutes"], 5);

    let beat = || app.call("POST", "/api/daily/beat", None, Some(&cookie), true);
    let first = beat().await;
    assert_eq!(first.status, StatusCode::OK, "{:?}", first.body);
    assert_eq!(first.body, json!({"minutes": 1, "goal_minutes": 5, "goal_met": false}));
    assert_eq!(beat().await.body["minutes"], 1, "a second beat within the minute is not counted");

    exec(&app, "UPDATE study_days SET minutes = 4, last_beat_at = now() - interval '1 minute' WHERE user_id = $1", id)
        .await;
    assert_eq!(beat().await.body, json!({"minutes": 5, "goal_minutes": 5, "goal_met": true}));

    let plan = app.call("GET", "/api/daily", None, Some(&cookie), false).await;
    assert_eq!((&plan.body["minutes"], &plan.body["goal_met"]), (&json!(5), &json!(true)));
    assert_eq!(plan.body["streak"]["days"], 0, "time on a page is not a completed step");
    assert_eq!(plan.body["calendar"][0]["minutes"], 5);
    let earned: Vec<&str> = plan.body["badges"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|b| b["earned_at"].is_string())
        .map(|b| b["id"].as_str().unwrap())
        .collect();
    assert_eq!(earned, ["goal-1"]);

    // Raising the goal later does not take the day back.
    app.call("PATCH", "/api/auth/me", Some(json!({"daily_minutes": 30})), Some(&cookie), true).await;
    exec(&app, "UPDATE study_days SET last_beat_at = now() - interval '1 minute' WHERE user_id = $1", id).await;
    assert_eq!(beat().await.body, json!({"minutes": 6, "goal_minutes": 30, "goal_met": true}));

    // A goal lowered below today's minutes is met at once: reported by the
    // overview and stored, without waiting for a beat.
    exec(&app, "UPDATE study_days SET goal_met = false WHERE user_id = $1", id).await;
    let open = app.call("GET", "/api/daily", None, Some(&cookie), false).await;
    assert_eq!((&open.body["goal_met"], &open.body["calendar"][0]["goal_met"]), (&json!(false), &json!(false)));
    app.call("PATCH", "/api/auth/me", Some(json!({"daily_minutes": 5})), Some(&cookie), true).await;
    let stored = app
        .db
        .query_one_raw(Statement::from_sql_and_values(
            sea_orm::DatabaseBackend::Postgres,
            "SELECT goal_met FROM study_days WHERE user_id = $1",
            [id.into()],
        ))
        .await
        .unwrap()
        .unwrap();
    assert!(stored.try_get::<bool>("", "goal_met").unwrap(), "the profile update stores it");
    exec(&app, "UPDATE study_days SET goal_met = false WHERE user_id = $1", id).await;
    let met = app.call("GET", "/api/daily", None, Some(&cookie), false).await;
    assert_eq!(
        (&met.body["goal_met"], &met.body["calendar"][0]["goal_met"]),
        (&json!(true), &json!(true)),
        "the overview reports it even before it is stored"
    );
}

#[tokio::test]
async fn the_daily_goal_and_reminder_hour_are_validated() {
    let Some(app) = test_app().await else { return };
    let (cookie, me) = app.register().await;
    assert_eq!((&me["daily_minutes"], &me["reminder_hour"]), (&json!(15), &Value::Null));
    let patch = |body: Value| app.call("PATCH", "/api/auth/me", Some(body), Some(&cookie), true);
    for bad in [json!({"daily_minutes": 4}), json!({"daily_minutes": 241}), json!({"reminder_hour": 24})] {
        assert_eq!(patch(bad.clone()).await.status, StatusCode::UNPROCESSABLE_ENTITY, "{bad}");
    }
    assert_eq!(patch(json!({"reminder_hour": 7})).await.body["reminder_hour"], 7);
    assert_eq!(patch(json!({"display_name": "Still seven"})).await.body["reminder_hour"], 7, "left out, left alone");
    assert_eq!(patch(json!({"reminder_hour": null})).await.body["reminder_hour"], Value::Null);
}

/// The learner's practice schedule for add-two: (box, due, solved_again_on).
async fn practice_row(app: &TestApp, id: uuid::Uuid) -> (i16, String, Option<String>) {
    let r = app
        .db
        .query_one_raw(Statement::from_sql_and_values(
            sea_orm::DatabaseBackend::Postgres,
            "SELECT box, due::text AS due, solved_again_on::text AS again FROM practice_reviews \
             WHERE user_id = $1 AND problem_slug = 'add-two'",
            [id.into()],
        ))
        .await
        .unwrap()
        .expect("scheduled");
    (r.try_get("", "box").unwrap(), r.try_get("", "due").unwrap(), r.try_get("", "again").unwrap())
}

#[tokio::test]
async fn solved_problems_come_back_and_one_is_offered_a_day() {
    let Some(app) = test_app().await else { return };
    if grader().is_none() {
        return;
    }
    let (cookie, _) = app.register().await;
    let id = user_id(&app, &cookie).await;
    let (right, wrong) = ("def add_two(a, b):\n    return a + b\n", "def add_two(a, b):\n    return a - b\n");
    let submit = |code: &'static str| {
        let body = json!({"target_kind": "problem", "target_slug": "add-two", "language": "python", "code": code});
        app.call("POST", "/api/submissions", Some(body), Some(&cookie), true)
    };
    let daily = || app.call("GET", "/api/daily", None, Some(&cookie), false);
    let today: chrono::NaiveDate = daily().await.body["day"].as_str().unwrap().parse().unwrap();
    let day = |n: u64| (today + chrono::Days::new(n)).to_string();

    // A failing attempt schedules nothing.
    let r = submit(wrong).await;
    assert_eq!(r.body["passed"], false, "{:?}", r.body);
    assert!(r.body.get("schedule").is_none(), "{:?}", r.body);
    assert_eq!(count(&app, "SELECT count(*) AS n FROM practice_reviews WHERE user_id = $1", id).await, 0);

    // The first solve: box 1, due in three days, not offered before then.
    let r = submit(right).await;
    assert_eq!(r.body["schedule"], json!({"change": "scheduled", "box": 1, "due": day(3)}), "{:?}", r.body);
    assert_eq!(daily().await.body["code_again"], Value::Null);

    // Solving it again early changes nothing.
    let r = submit(right).await;
    assert_eq!(r.body["schedule"], json!({"change": "unchanged", "box": 1, "due": day(3)}));
    assert_eq!(practice_row(&app, id).await, (1, day(3), None));

    // Three days on (as if): due, and offered to solve from scratch. With
    // every problem solved there is no new one to suggest.
    exec(&app, "UPDATE practice_reviews SET due = due - 3 WHERE user_id = $1", id).await;
    exec(&app, "UPDATE submissions SET created_at = created_at - interval '3 days' WHERE user_id = $1", id).await;
    let plan = daily().await;
    assert_eq!(
        plan.body["code_again"],
        json!({"slug": "add-two", "title": "Add Two", "difficulty": "easy", "path": "/practice/add-two?again=1",
               "days_since_solved": 3, "due_count": 1, "done": false, "comes_back": null})
    );
    assert_eq!(plan.body["code"], Value::Null, "no problem is offered again at random");

    // A failing attempt changes nothing, and is left to the "solve again" step.
    assert_eq!(submit(wrong).await.body["passed"], false);
    assert_eq!(practice_row(&app, id).await, (1, today.to_string(), None));
    let plan = daily().await;
    assert_eq!(plan.body["code_again"]["done"], false);
    assert_eq!(plan.body["code"], Value::Null, "not shown twice");

    // Solved once due: up a box, a week away, and today's step is done.
    let r = submit(right).await;
    assert_eq!(r.body["schedule"], json!({"change": "advanced", "box": 2, "due": day(7)}));
    assert_eq!(practice_row(&app, id).await, (2, day(7), Some(today.to_string())));
    assert_eq!(
        daily().await.body["code_again"],
        json!({"slug": "add-two", "title": "Add Two", "difficulty": "easy", "path": "/practice/add-two",
               "days_since_solved": 0, "due_count": 0, "done": true, "comes_back": day(7)})
    );

    // One a day: due again (as if), it still shows as today's done step.
    exec(&app, "UPDATE practice_reviews SET due = due - 7 WHERE user_id = $1", id).await;
    let plan = daily().await;
    assert_eq!((&plan.body["code_again"]["done"], &plan.body["code_again"]["due_count"]), (&json!(true), &json!(1)));
    // The next day it is offered again.
    exec(&app, "UPDATE practice_reviews SET solved_again_on = solved_again_on - 1 WHERE user_id = $1", id).await;
    assert_eq!(daily().await.body["code_again"]["done"], false);
}

#[tokio::test]
async fn the_migration_schedules_every_solved_problem_in_box_one() {
    use sea_orm::TransactionTrait;
    let Some(app) = test_app().await else { return };
    let (cookie, _) = app.register().await;
    let id = user_id(&app, &cookie).await;
    // All of it runs in one transaction that is rolled back at the end: the
    // backfill reads every learner's submissions, and the tests running
    // beside this one must never see what it writes.
    let txn = app.db.begin().await.unwrap();
    let run = |sql: String| {
        let txn = &txn;
        async move {
            txn.execute_raw(Statement::from_sql_and_values(sea_orm::DatabaseBackend::Postgres, sql, [id.into()]))
                .await
                .unwrap();
        }
    };
    let schedule = || async {
        txn.query_all_raw(Statement::from_sql_and_values(
            sea_orm::DatabaseBackend::Postgres,
            "SELECT problem_slug, box, due::text AS due FROM practice_reviews WHERE user_id = $1 ORDER BY problem_slug",
            [id.into()],
        ))
        .await
        .unwrap()
        .iter()
        .map(|r| {
            let slug: String = r.try_get("", "problem_slug").unwrap();
            (slug, r.try_get::<i16>("", "box").unwrap(), r.try_get::<String>("", "due").unwrap())
        })
        .collect::<Vec<_>>()
    };
    let backfill = || async { txn.execute_unprepared(migration::PRACTICE_BACKFILL).await.unwrap() };

    // Solved before the schedule existed, the latest pass at 20:00 UTC on
    // 10 March: the 11th in Auckland. A later failing attempt and a problem
    // never passed do not count.
    run("UPDATE users SET timezone = 'Pacific/Auckland' WHERE id = $1".into()).await;
    let old = |slug: &str, passed: bool, at: &str| {
        format!(
            "INSERT INTO submissions (id, user_id, target_kind, target_slug, language, code, passed, passed_count, \
             total_count, results, created_at) \
             VALUES (gen_random_uuid(), $1, 'problem', '{slug}', 'python', '', {passed}, 0, 2, '[]', '{at}')"
        )
    };
    run(old("add-two", true, "2026-03-01 10:00+00")).await;
    run(old("add-two", true, "2026-03-10 20:00+00")).await;
    run(old("add-two", false, "2026-03-12 10:00+00")).await;
    run(old("never-passed", false, "2026-03-12 10:00+00")).await;
    backfill().await;
    assert_eq!(
        schedule().await,
        [("add-two".to_string(), 1, "2026-03-14".to_string())],
        "three days after their own day"
    );

    // A schedule that exists is left as it is.
    run("UPDATE practice_reviews SET box = 3, due = '2026-06-01' WHERE user_id = $1".into()).await;
    backfill().await;
    assert_eq!(schedule().await, [("add-two".to_string(), 3, "2026-06-01".to_string())]);

    // Misses count from the migration on: a question starts with none,
    // whatever its box.
    run("INSERT INTO review_items (user_id, question, box, due) VALUES ($1, 'basics/intro/hello#1', 1, '2026-03-13')"
        .into())
    .await;
    let lapses = txn
        .query_one_raw(Statement::from_sql_and_values(
            sea_orm::DatabaseBackend::Postgres,
            "SELECT lapses FROM review_items WHERE user_id = $1",
            [id.into()],
        ))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(lapses.try_get::<i16>("", "lapses").unwrap(), 0);
    txn.rollback().await.unwrap();
    assert_eq!(
        count(&app, "SELECT count(*) AS n FROM practice_reviews WHERE user_id = $1", id).await,
        0,
        "rolled back"
    );
}

#[tokio::test]
async fn every_miss_of_a_review_question_counts_and_a_right_answer_never_takes_one_back() {
    let Some(app) = test_app().await else { return };
    let (cookie, _) = app.register().await;
    let id = user_id(&app, &cookie).await;
    let lapses = |n: u8| {
        let sql = format!(
            "SELECT lapses::bigint AS n FROM review_items WHERE user_id = $1 AND question = 'basics/intro/hello#{n}'"
        );
        let app = &app;
        async move { count(app, &sql, id).await }
    };
    let quiz = |answers: Value| {
        app.call(
            "POST",
            "/api/quizzes/basics/intro/hello/grade",
            Some(json!({ "answers": answers })),
            Some(&cookie),
            true,
        )
    };

    // A graded quiz: each missed question counts once.
    assert_eq!(quiz(json!([1, 0])).await.status, StatusCode::OK);
    assert_eq!((lapses(1).await, lapses(2).await), (0, 1));
    assert_eq!(quiz(json!([0, 0])).await.status, StatusCode::OK);
    assert_eq!((lapses(1).await, lapses(2).await), (1, 2));

    // The text review: a wrong answer counts, a right one changes nothing.
    exec(&app, "UPDATE review_items SET due = due - 1 WHERE user_id = $1", id).await;
    let answer = |question: &'static str, chosen: usize| {
        let body = json!({"question": question, "chosen": chosen});
        app.call("POST", "/api/daily/review/answer", Some(body), Some(&cookie), true)
    };
    assert_eq!(answer("basics/intro/hello#2", 0).await.body["correct"], false);
    assert_eq!(answer("basics/intro/hello#1", 1).await.body["correct"], true);
    assert_eq!((lapses(1).await, lapses(2).await), (1, 3));

    // The audio review: "missed it" counts once, however often it is set.
    let day: chrono::NaiveDate =
        app.call("GET", "/api/daily", None, Some(&cookie), false).await.body["day"].as_str().unwrap().parse().unwrap();
    let items = json!([{"question": "basics/intro/hello#1", "lesson": "basics/intro/hello", "lesson_title": "Hello",
                        "start": 0.0, "box": 3, "got": null}]);
    app.db
        .execute_raw(Statement::from_sql_and_values(
            sea_orm::DatabaseBackend::Postgres,
            "INSERT INTO audio_reviews (user_id, day, key, items, duration, bytes) VALUES ($1, $2, 'reviews/x.mp3', $3, 1, 1)",
            [id.into(), day.into(), items.into()],
        ))
        .await
        .unwrap();
    for got in [false, false, true] {
        app.state.review.grade(id, day, "basics/intro/hello#1", got).await.unwrap();
    }
    assert_eq!((lapses(1).await, lapses(2).await), (2, 3));
}

#[tokio::test]
async fn weak_spots_rank_lessons_by_misses_on_questions_not_yet_learned() {
    let Some(app) = test_app().await else { return };
    let (cookie, _) = app.register().await;
    let id = user_id(&app, &cookie).await;
    let weak = || async { app.call("GET", "/api/daily", None, Some(&cookie), false).await.body["weak"].clone() };
    assert_eq!(weak().await, json!([]));
    exec(
        &app,
        "INSERT INTO review_items (user_id, question, box, due, lapses) VALUES \
           ($1, 'basics/intro/hello#1', 1, current_date, 3), \
           ($1, 'basics/intro/hello#2', 4, current_date, 5), \
           ($1, 'lang/syntax/loops#1', 2, current_date, 2), \
           ($1, 'lang/syntax/loops#2', 3, current_date, 2), \
           ($1, 'lang/syntax/loops#3', 1, current_date, 0), \
           ($1, 'lang/syntax/variables#1', 1, current_date, 1), \
           ($1, 'gone/lesson/here#1', 1, current_date, 9)",
        id,
    )
    .await;
    // hello#2 is in box 4: learned since its misses. variables has one miss,
    // under the threshold of two. A lesson no longer in the curriculum is
    // left out.
    assert_eq!(
        weak().await,
        json!([
            {"slug": "lang/syntax/loops", "title": "Loops", "misses": 4, "questions": 2},
            {"slug": "basics/intro/hello", "title": "Hello", "misses": 3, "questions": 1},
        ])
    );
    exec(&app, "UPDATE review_items SET lapses = 2 WHERE user_id = $1 AND question = 'lang/syntax/variables#1'", id)
        .await;
    assert_eq!(weak().await.as_array().unwrap().len(), 3);
}

#[tokio::test]
async fn an_enrolled_elective_offers_an_exercise_from_the_lessons_opened() {
    let Some(app) = test_app().await else { return };
    let (cookie, _) = app.register().await;
    let id = user_id(&app, &cookie).await;
    let daily = || app.call("GET", "/api/daily", None, Some(&cookie), false);
    let status = |lesson: &'static str, status: &'static str| {
        let path = format!("/api/progress/lessons/{lesson}");
        let (app, cookie) = (&app, &cookie);
        async move { app.call("PUT", &path, Some(json!({ "status": status })), Some(cookie), true).await }
    };
    let submitted = |exercise: &str, passed: bool, at: &str| {
        format!(
            "INSERT INTO submissions (id, user_id, target_kind, target_slug, language, code, passed, passed_count, \
             total_count, results, created_at) \
             VALUES (gen_random_uuid(), $1, 'exercise', 'lang/syntax/loops#{exercise}', 'rust', '', {passed}, 0, 2, \
                     '[]', {at})"
        )
    };

    // Not enrolled: nothing, even with a lesson open. Enrolled with no lesson
    // opened: the next lesson (Variables) has no exercise, so still nothing.
    status("lang/syntax/loops", "in_progress").await;
    assert_eq!(daily().await.body["elective_code"], json!([]));
    exec(&app, "DELETE FROM lesson_progress WHERE user_id = $1", id).await;
    let r = app.call("PUT", "/api/electives/lang", Some(json!({"enrolled": true})), Some(&cookie), true).await;
    assert_eq!(r.status, StatusCode::OK);
    assert_eq!(daily().await.body["elective_code"], json!([]));

    // A lesson in progress offers its first unsolved exercise.
    status("lang/syntax/loops", "in_progress").await;
    let rust_add = json!({
        "track_slug": "lang", "track_title": "A Language", "slug": "lang/syntax/loops#rust-add",
        "title": "Fix it: add two numbers", "lesson_slug": "lang/syntax/loops", "lesson_title": "Loops",
        "path": "/learn/lang/syntax/loops#exercise-rust-add", "attempted": false, "passed": false,
    });
    assert_eq!(daily().await.body["elective_code"], json!([rust_add]));

    // Solved on an earlier day: the next one.
    exec(&app, &submitted("rust-add", true, "now() - interval '2 days'"), id).await;
    let plan = daily().await;
    assert_eq!(plan.body["elective_code"][0]["slug"], "lang/syntax/loops#go-add");
    assert_eq!(plan.body["elective_code"][0]["path"], "/learn/lang/syntax/loops#exercise-go-add");

    // Everything in the lessons opened is solved, and the next lesson has
    // no exercise: nothing to offer.
    exec(&app, &submitted("go-add", true, "now() - interval '2 days'"), id).await;
    assert_eq!(daily().await.body["elective_code"], json!([]));

    // Today's attempt stays the day's exercise, solved or not.
    exec(&app, &submitted("rust-add", false, "now()"), id).await;
    let plan = daily().await;
    let mut attempted = rust_add.clone();
    attempted["attempted"] = json!(true);
    assert_eq!(plan.body["elective_code"], json!([attempted]));
    assert_eq!(plan.body["code"]["path"], "/learn/lang/syntax/loops#exercise-rust-add", "the Code row links to it too");
    exec(&app, &submitted("rust-add", true, "now()"), id).await;
    assert_eq!(daily().await.body["elective_code"][0]["passed"], true);

    // Leaving the track takes it out of the plan.
    app.call("PUT", "/api/electives/lang", Some(json!({"enrolled": false})), Some(&cookie), true).await;
    assert_eq!(daily().await.body["elective_code"], json!([]));
}

#[tokio::test]
async fn the_reminder_goes_once_a_day_to_learners_whose_goal_is_open() {
    let Some(app) = test_app().await else { return };
    let _round = REMINDER_ROUNDS.lock().await;
    let (open, open_me) = app.register().await;
    let (met, met_me) = app.register().await;
    let (unverified, unverified_me) = app.register().await;
    let (open_id, met_id, unverified_id) =
        (user_id(&app, &open).await, user_id(&app, &met).await, user_id(&app, &unverified).await);
    // Everyone asks for a reminder at the current hour (their zone is UTC).
    for id in [open_id, met_id, unverified_id] {
        exec(
            &app,
            "UPDATE users SET reminder_hour = extract(hour FROM now() AT TIME ZONE 'UTC')::int WHERE id = $1",
            id,
        )
        .await;
    }
    for id in [open_id, met_id] {
        exec(&app, "UPDATE users SET email_verified_at = now() WHERE id = $1", id).await;
    }
    exec(
        &app,
        "INSERT INTO study_days (user_id, day, minutes, goal_met) VALUES ($1, (now() AT TIME ZONE 'UTC')::date, 15, true)",
        met_id,
    )
    .await;

    let to = |me: &Value| me["email"].as_str().unwrap().to_string();
    let reminders = |address: String| {
        app.emails.lock().unwrap().iter().filter(|e| e.to == address && e.subject.contains("study for today")).count()
    };
    app.state.daily.send_reminders(&app.state.mailer, &app.state.push, "https://ascend.test").await.unwrap();
    assert_eq!(reminders(to(&open_me)), 1);
    assert_eq!(reminders(to(&met_me)), 0, "the goal is met");
    assert_eq!(reminders(to(&unverified_me)), 0, "the address is not confirmed");
    let sent = app
        .emails
        .lock()
        .unwrap()
        .iter()
        .find(|e| e.to == to(&open_me) && e.subject.contains("study for today"))
        .cloned()
        .unwrap();
    assert!(sent.text.contains("https://ascend.test/dashboard") && sent.text.contains("15 minutes"), "{}", sent.text);

    app.state.daily.send_reminders(&app.state.mailer, &app.state.push, "https://ascend.test").await.unwrap();
    assert_eq!(reminders(to(&open_me)), 1, "once a day");
}

/// A reminder round claims every due learner in the shared database, so
/// tests that run one take turns: otherwise one test's round could send
/// another test's reminder.
static REMINDER_ROUNDS: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// A stand-in push service on 127.0.0.1: `POST /push/<id>` is accepted
/// (201), `POST /gone/<id>` answers 410. It keeps every request.
#[derive(Clone, Default)]
struct PushInbox(Arc<std::sync::Mutex<Vec<Pushed>>>);

/// One request the stand-in received: its path, headers and body.
type Pushed = (String, http::HeaderMap, Vec<u8>);

impl PushInbox {
    fn to(&self, endpoint: &str) -> Vec<(http::HeaderMap, Vec<u8>)> {
        let path = endpoint.split_once("127.0.0.1").and_then(|(_, rest)| rest.split_once('/')).unwrap().1;
        let all = self.0.lock().unwrap();
        all.iter()
            .filter(|(p, _, _)| p.trim_start_matches('/') == path)
            .map(|(_, h, b)| (h.clone(), b.clone()))
            .collect()
    }
}

async fn mock_push_service() -> (String, PushInbox) {
    use axum::extract::Path;
    let inbox = PushInbox::default();
    let kept = inbox.clone();
    let router = axum::Router::new().route(
        "/{kind}/{id}",
        axum::routing::post(
            move |Path((kind, id)): Path<(String, String)>, headers: http::HeaderMap, body: axum::body::Bytes| {
                let kept = kept.clone();
                async move {
                    kept.0.lock().unwrap().push((format!("/{kind}/{id}"), headers, body.to_vec()));
                    if kind == "gone" { StatusCode::GONE } else { StatusCode::CREATED }
                }
            },
        ),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    (format!("http://{addr}"), inbox)
}

/// A test app with push set up (a fresh VAPID pair), and its public key.
async fn push_app() -> Option<(TestApp, String)> {
    let (public_key, private_key) = ascend_core::webpush::generate_keys();
    let key = public_key.clone();
    let app = test_app_with(move |c| {
        c.push = Some(ascend_core::config::PushConfig {
            public_key,
            private_key: SecretString::from(private_key),
            subject: "mailto:ops@example.com".into(),
        })
    })
    .await?;
    Some((app, key))
}

/// The same app, sending to the local stand-in instead of the real push
/// services: the test replaces the service's endpoint check.
fn sending_locally(app: TestApp) -> TestApp {
    let mut state = app.state.clone();
    let local: ascend_core::services::push::EndpointCheck =
        Arc::new(|u: &url::Url| u.scheme() == "http" && u.host_str() == Some("127.0.0.1"));
    state.push = state.push.clone().with_endpoint_check(local);
    TestApp { router: app::build(state.clone()), state, ..app }
}

/// A browser's subscription at `endpoint`, and the private key and auth
/// secret the browser would decrypt with.
fn subscription(endpoint: String) -> (Value, Vec<u8>, Vec<u8>) {
    use ascend_core::webpush::{b64, generate_keys, unb64};
    let (public, private) = generate_keys();
    let auth = uuid::Uuid::new_v4().as_bytes().to_vec();
    let json = json!({"endpoint": endpoint, "expirationTime": null, "keys": {"p256dh": public, "auth": b64(&auth)}});
    (json, unb64(&private).unwrap(), auth)
}

#[tokio::test]
async fn push_subscriptions_accept_only_known_push_services() {
    let Some((app, key)) = push_app().await else { return };
    let (cookie, _) = app.register().await;
    assert_eq!(app.call("GET", "/api/push/key", None, None, false).await.status, StatusCode::UNAUTHORIZED);
    let r = app.call("GET", "/api/push/key", None, Some(&cookie), false).await;
    assert_eq!(r.body, json!({"public_key": key}));
    assert_eq!(app.call("GET", "/api/features", None, None, false).await.body["push"], true);

    let fcm = || format!("https://fcm.googleapis.com/fcm/send/{}", uuid::Uuid::now_v7());
    let save = |body: Value| app.call("POST", "/api/push/subscriptions", Some(body), Some(&cookie), true);
    let (good, _, _) = subscription(fcm());
    let no_csrf = app.call("POST", "/api/push/subscriptions", Some(good.clone()), Some(&cookie), false).await;
    assert_eq!(no_csrf.status, StatusCode::FORBIDDEN);
    for endpoint in [
        "http://fcm.googleapis.com/fcm/send/abc",
        "https://142.250.1.95/fcm/send/abc",
        "https://[::1]/abc",
        "https://localhost/abc",
        "https://metadata.google.internal/computeMetadata/v1/",
        "https://10.0.0.7/abc",
        "https://push.example.com/abc",
        "https://fcm.googleapis.com.example.com/abc",
        "not a url",
    ] {
        let (body, _, _) = subscription(endpoint.into());
        let r = save(body).await;
        assert_eq!(r.status, StatusCode::UNPROCESSABLE_ENTITY, "{endpoint}: {:?}", r.body);
    }
    let mut bad_keys = good.clone();
    bad_keys["keys"]["auth"] = json!("c2hvcnQ");
    assert_eq!(save(bad_keys).await.status, StatusCode::UNPROCESSABLE_ENTITY);

    let r = save(good.clone()).await;
    assert_eq!((r.status, &r.body), (StatusCode::OK, &json!({"devices": 1})));
    assert_eq!(save(good.clone()).await.body, json!({"devices": 1}), "saving again changes nothing");
    let list = app.call("GET", "/api/push/subscriptions", None, Some(&cookie), false).await;
    assert_eq!(list.body, json!({"endpoints": [good["endpoint"]]}));
    let remove = |endpoint: &Value| {
        app.call("DELETE", "/api/push/subscriptions", Some(json!({"endpoint": endpoint})), Some(&cookie), true)
    };
    assert_eq!(remove(&good["endpoint"]).await.body, json!({"removed": true}));
    assert_eq!(remove(&good["endpoint"]).await.body, json!({"removed": false}));

    // Another learner cannot remove it; saving it moves the device to them.
    let (other, _) = app.register().await;
    save(good.clone()).await;
    let theirs = app
        .call("DELETE", "/api/push/subscriptions", Some(json!({"endpoint": good["endpoint"]})), Some(&other), true)
        .await;
    assert_eq!(theirs.body, json!({"removed": false}));
    let moved = app.call("POST", "/api/push/subscriptions", Some(good.clone()), Some(&other), true).await;
    assert_eq!(moved.body, json!({"devices": 1}));
    let mine = app.call("GET", "/api/push/subscriptions", None, Some(&cookie), false).await;
    assert_eq!(mine.body, json!({"endpoints": []}));

    // At most ten devices: past that, the one heard from least recently goes.
    let id = user_id(&app, &cookie).await;
    let mut endpoints = Vec::new();
    for n in 1..=10 {
        let (body, _, _) = subscription(fcm());
        assert_eq!(save(body.clone()).await.body, json!({"devices": n}));
        endpoints.push(body["endpoint"].as_str().unwrap().to_string());
    }
    // The first device received a reminder lately; the second never did.
    exec(&app, "UPDATE push_subscriptions SET last_success_at = now() WHERE user_id = $1 AND created_at = (SELECT min(created_at) FROM push_subscriptions WHERE user_id = $1)", id).await;
    let (eleventh, _, _) = subscription(fcm());
    assert_eq!(save(eleventh.clone()).await.body, json!({"devices": 10}));
    let kept = app.call("GET", "/api/push/subscriptions", None, Some(&cookie), false).await;
    let kept: Vec<&str> = kept.body["endpoints"].as_array().unwrap().iter().map(|e| e.as_str().unwrap()).collect();
    assert!(kept.contains(&endpoints[0].as_str()) && !kept.contains(&endpoints[1].as_str()), "{kept:?}");
    assert!(kept.contains(&eleventh["endpoint"].as_str().unwrap()));

    // Without keys, push is off and says so.
    let Some(plain) = test_app().await else { return };
    let (cookie, _) = plain.register().await;
    assert_eq!(plain.call("GET", "/api/features", None, None, false).await.body["push"], false);
    assert_eq!(
        plain.call("GET", "/api/push/key", None, Some(&cookie), false).await.status,
        StatusCode::SERVICE_UNAVAILABLE
    );
    let r = plain.call("POST", "/api/push/subscriptions", Some(good), Some(&cookie), true).await;
    assert_eq!(r.status, StatusCode::SERVICE_UNAVAILABLE);
}

#[tokio::test]
async fn the_reminder_reaches_learners_by_push_once_a_day() {
    let Some((app, key)) = push_app().await else { return };
    let app = sending_locally(app);
    let _round = REMINDER_ROUNDS.lock().await;
    let (base, inbox) = mock_push_service().await;

    // Push only (address not confirmed), push and email, a device that is
    // gone, and nothing to reach.
    let (pushed, _) = app.register().await;
    let (both, both_me) = app.register().await;
    let (gone, _) = app.register().await;
    let (nothing, _) = app.register().await;
    let mut ids = Vec::new();
    for c in [&pushed, &both, &gone, &nothing] {
        let id = user_id(&app, c).await;
        exec(
            &app,
            "UPDATE users SET reminder_hour = extract(hour FROM now() AT TIME ZONE 'UTC')::int WHERE id = $1",
            id,
        )
        .await;
        ids.push(id);
    }
    exec(&app, "UPDATE users SET email_verified_at = now() WHERE id = $1", ids[1]).await;
    let mut devices = Vec::new();
    for (c, kind) in [(&pushed, "push"), (&both, "push"), (&gone, "gone")] {
        let (body, private, auth) = subscription(format!("{base}/{kind}/{}", uuid::Uuid::now_v7()));
        let r = app.call("POST", "/api/push/subscriptions", Some(body.clone()), Some(c), true).await;
        assert_eq!(r.status, StatusCode::OK, "{:?}", r.body);
        devices.push((body["endpoint"].as_str().unwrap().to_string(), private, auth));
    }
    let app = &app;
    let reminded = |id: uuid::Uuid| async move {
        count(app, "SELECT count(*)::bigint AS n FROM users WHERE id = $1 AND reminded_on IS NOT NULL", id).await
    };

    // Email off: push alone reaches the first two.
    let no_email = ascend_core::email::Mailer::Disabled;
    app.state.daily.send_reminders(&no_email, &app.state.push, "https://ascend.test").await.unwrap();
    let (endpoint, private, auth) = &devices[0];
    let got = inbox.to(endpoint);
    assert_eq!(got.len(), 1);
    let (headers, body) = &got[0];
    let header = |name: &str| headers.get(name).and_then(|v| v.to_str().ok()).unwrap_or_default().to_string();
    assert_eq!(header("content-encoding"), "aes128gcm");
    assert_eq!(header("ttl"), "14400");
    assert_eq!(header("topic"), "daily");
    let authorization = header("authorization");
    let (token, k) = authorization.strip_prefix("vapid t=").unwrap().split_once(", k=").unwrap();
    assert_eq!(k, key);
    let claims = token.split('.').nth(1).unwrap();
    let claims: Value = serde_json::from_slice(&ascend_core::webpush::unb64(claims).unwrap()).unwrap();
    assert_eq!((&claims["aud"], &claims["sub"]), (&json!(base), &json!("mailto:ops@example.com")));
    let message = ascend_core::webpush::decrypt(body, private, auth).expect("decrypts with the subscription's key");
    let message: Value = serde_json::from_slice(&message).unwrap();
    assert_eq!(message["title"], "Your Ascend study for today");
    assert_eq!((&message["url"], &message["tag"]), (&json!("https://ascend.test/dashboard"), &json!("daily-reminder")));
    assert!(message["body"].as_str().unwrap().contains("15 minutes"), "{message}");
    assert_eq!(inbox.to(&devices[1].0).len(), 1);

    // The gone device was tried once and forgotten; the learner with no
    // channel was not claimed, so a later round with email may still reach them.
    assert_eq!(inbox.to(&devices[2].0).len(), 1);
    assert_eq!(count(app, "SELECT count(*)::bigint AS n FROM push_subscriptions WHERE user_id = $1", ids[2]).await, 0);
    assert_eq!((reminded(ids[0]).await, reminded(ids[2]).await, reminded(ids[3]).await), (1, 1, 0));

    // Once a day, whatever the channels.
    app.state.daily.send_reminders(&app.state.mailer, &app.state.push, "https://ascend.test").await.unwrap();
    assert_eq!((inbox.to(&devices[0].0).len(), inbox.to(&devices[1].0).len()), (1, 1));
    let reminder_emails = || {
        let all = app.emails.lock().unwrap();
        all.iter().filter(|e| e.to == both_me["email"] && e.subject.contains("study for today")).count()
    };
    assert_eq!(reminder_emails(), 0, "claimed by the first round, which had no email");

    // With email on, the next day, a learner with both gets both, and one
    // with only push gets push.
    exec(app, "UPDATE users SET reminded_on = reminded_on - 1 WHERE id = $1", ids[0]).await;
    exec(app, "UPDATE users SET reminded_on = reminded_on - 1 WHERE id = $1", ids[1]).await;
    let reached =
        app.state.daily.send_reminders(&app.state.mailer, &app.state.push, "https://ascend.test").await.unwrap();
    assert!(reached >= 2);
    assert_eq!((inbox.to(&devices[0].0).len(), inbox.to(&devices[1].0).len()), (2, 2));
    assert_eq!(reminder_emails(), 1);
}

#[tokio::test]
async fn a_test_notification_goes_to_the_learners_own_devices() {
    let Some((app, _)) = push_app().await else { return };
    let app = sending_locally(app);
    let (base, inbox) = mock_push_service().await;
    let (cookie, _) = app.register().await;
    let (other, _) = app.register().await;
    let test = || app.call("POST", "/api/push/test", None, Some(&cookie), true);
    assert_eq!(test().await.body, json!({"devices": 0, "delivered": 0}));

    let (mine, private, auth) = subscription(format!("{base}/push/{}", uuid::Uuid::now_v7()));
    let (theirs, _, _) = subscription(format!("{base}/push/{}", uuid::Uuid::now_v7()));
    app.call("POST", "/api/push/subscriptions", Some(mine.clone()), Some(&cookie), true).await;
    app.call("POST", "/api/push/subscriptions", Some(theirs.clone()), Some(&other), true).await;
    let r = test().await;
    assert_eq!((r.status, &r.body), (StatusCode::OK, &json!({"devices": 1, "delivered": 1})));
    let got = inbox.to(mine["endpoint"].as_str().unwrap());
    let message = ascend_core::webpush::decrypt(&got[0].1, &private, &auth).unwrap();
    let message: Value = serde_json::from_slice(&message).unwrap();
    assert_eq!((&message["tag"], &message["url"]), (&json!("test"), &json!("http://localhost:8080/profile")));
    assert!(inbox.to(theirs["endpoint"].as_str().unwrap()).is_empty(), "only the caller's devices");
    assert_eq!(app.call("POST", "/api/push/test", None, Some(&cookie), false).await.status, StatusCode::FORBIDDEN);

    // Ten an hour.
    for _ in 0..8 {
        assert_eq!(test().await.status, StatusCode::OK);
    }
    let r = test().await;
    assert_eq!(r.status, StatusCode::TOO_MANY_REQUESTS);
    assert!(r.headers.contains_key("retry-after"));
}

/// One builder for every test that compiles Rust or Go. Absent workspace
/// (`make builder`) skips those tests locally; CI sets BUILDER_REQUIRED.
fn builder() -> Option<ascend_builder::Builder> {
    static BUILDER: std::sync::OnceLock<Option<ascend_builder::Builder>> = std::sync::OnceLock::new();
    BUILDER
        .get_or_init(|| {
            let dir = std::env::var("BUILDER_DIR")
                .map(Into::into)
                .unwrap_or_else(|_| std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../runtimes/builder"));
            match ascend_builder::Builder::load(&dir, ascend_builder::Options::default()) {
                Ok(b) => Some(b),
                Err(e) if std::env::var_os("BUILDER_REQUIRED").is_none() => {
                    eprintln!("builder unavailable ({e}); Rust and Go tests skip");
                    None
                }
                Err(e) => panic!("{e}"),
            }
        })
        .clone()
}

/// The test app with the local builder, when there is one and a grader.
async fn program_app() -> Option<TestApp> {
    let app = test_app().await?;
    let (Some(_), Some(b)) = (grader(), builder()) else { return None };
    let state = app.state.clone().with_builder(Some(ascend_core::services::building::BuildBackend::Local(b)));
    Some(TestApp { router: app::build(state.clone()), state, ..app })
}

const RUST_EXERCISE: &str = "lang/syntax/loops#rust-add";
const GO_EXERCISE: &str = "lang/syntax/loops#go-add";

fn check<'a>(body: &'a Value, id: &str) -> &'a Value {
    body["checks"].as_array().unwrap().iter().find(|c| c["id"] == id).unwrap_or(&Value::Null)
}

#[tokio::test]
async fn program_exercises_are_built_run_and_checked() {
    let Some(app) = program_app().await else { return };
    let (cookie, _) = app.register().await;
    let submit = |target: &str, language: &str, code: &str| {
        let body = json!({"target_kind": "exercise", "target_slug": target, "language": language, "code": code});
        app.call("POST", "/api/submissions", Some(body), Some(&cookie), true)
    };
    let features = app.call("GET", "/api/features", None, None, false).await;
    assert_eq!(features.body["compiled_exercises"], true);

    // The lesson carries the program form's public fields.
    let lesson = app.call("GET", "/api/lessons/lang/syntax/loops", None, None, false).await;
    let rust = lesson.body["exercises"].as_array().unwrap().iter().find(|e| e["id"] == "rust-add").unwrap();
    assert_eq!(rust["test_names"], json!({"rust": ["adds_small_numbers", "adds_negatives"]}));
    assert_eq!((rust["entry"].as_str(), rust["tests"].as_array().map(Vec::len)), (Some(""), Some(0)));

    // Passing: 2 tests + lint + forbid, recorded as solved.
    let pass = submit(RUST_EXERCISE, "rust", "pub fn add(a: i32, b: i32) -> i32 {\n    a + b\n}\n").await;
    assert_eq!(pass.status, StatusCode::OK, "{:?}", pass.body);
    assert_eq!(
        (pass.body["passed"].as_bool(), pass.body["passed_count"].as_u64()),
        (Some(true), Some(4)),
        "{:?}",
        pass.body
    );
    assert_eq!(pass.body["total_count"], 4);
    assert_eq!(pass.body["language"], "rust");
    assert_eq!(pass.body["target_slug"], RUST_EXERCISE);
    assert_eq!(pass.body["compile_error"], Value::Null);
    let names: Vec<&str> = pass.body["tests"].as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap()).collect();
    assert_eq!(names, ["adds_small_numbers", "adds_negatives"]);
    assert_eq!(check(&pass.body, "lint")["passed"], true);
    assert_eq!(check(&pass.body, "forbid")["passed"], true);
    assert_eq!(pass.body["results"].as_array().unwrap().len(), 4, "tests and checks are stored");
    let attempts =
        app.call("GET", "/api/submissions/lang%2Fsyntax%2Floops%23rust-add", None, Some(&cookie), false).await;
    assert_eq!(attempts.body[0]["passed"], true);

    // Compile error: every test and the lint check fail; forbid is still judged.
    let broken = submit(RUST_EXERCISE, "rust", "pub fn add(a: i32, b: i32) -> i32 {\n    a + \"x\"\n}\n").await;
    assert_eq!(broken.status, StatusCode::OK);
    assert_eq!((broken.body["passed"].as_bool(), broken.body["passed_count"].as_u64()), (Some(false), Some(1)));
    assert!(broken.body["compile_error"].as_str().unwrap().contains("E0277"), "{:?}", broken.body);
    assert!(broken.body["tests"].as_array().unwrap().iter().all(|t| t["passed"] == false));
    assert_eq!(check(&broken.body, "lint")["passed"], false);
    assert_eq!(check(&broken.body, "forbid")["passed"], true);
    let d = &broken.body["diagnostics"][0];
    assert_eq!(
        (d["severity"].as_str(), d["file"].as_str(), d["line"].as_u64()),
        (Some("error"), Some("source"), Some(2))
    );

    // A failing test says why, with what the code printed.
    let wrong = submit(
        RUST_EXERCISE,
        "rust",
        "pub fn add(a: i32, b: i32) -> i32 {\n    println!(\"adding {a} and {b}\");\n    a - b\n}\n",
    )
    .await;
    assert_eq!((wrong.body["passed"].as_bool(), wrong.body["passed_count"].as_u64()), (Some(false), Some(2)));
    let first = &wrong.body["tests"][0];
    assert_eq!(first["passed"], false);
    let output = first["output"].as_str().unwrap();
    assert!(output.contains("adding 1 and 2") && output.contains("left: -1"), "{output}");

    // Tests green, a warning in the learner's file: the lint check fails.
    let lint =
        submit(RUST_EXERCISE, "rust", "pub fn add(a: i32, b: i32) -> i32 {\n    let unused = 1;\n    a + b\n}\n").await;
    assert_eq!((lint.body["passed"].as_bool(), lint.body["passed_count"].as_u64()), (Some(false), Some(3)));
    assert!(lint.body["tests"].as_array().unwrap().iter().all(|t| t["passed"] == true), "{:?}", lint.body);
    assert_eq!(check(&lint.body, "lint")["passed"], false);
    assert!(lint.body["diagnostics"].as_array().unwrap().iter().any(|d| d["code"] == "unused_variables"));

    // Tests green, no warnings, a forbid rule matched (a comment does not count).
    let forbid = submit(
        RUST_EXERCISE,
        "rust",
        "// not .wrapping_add( in a comment\npub fn add(a: i32, b: i32) -> i32 {\n    a.wrapping_add(b)\n}\n",
    )
    .await;
    assert_eq!((forbid.body["passed"].as_bool(), forbid.body["passed_count"].as_u64()), (Some(false), Some(3)));
    assert_eq!(check(&forbid.body, "lint")["passed"], true, "{:?}", forbid.body);
    let message = check(&forbid.body, "forbid")["message"].as_str().unwrap();
    assert_eq!(message, "Line 3: Use the `+` operator: this exercise is about plain addition.");

    // Go: no forbid rules, so 2 tests + lint.
    let go_pass = submit(GO_EXERCISE, "go", "package exercise\n\nfunc Add(a, b int) int {\n\treturn a + b\n}\n").await;
    assert_eq!(go_pass.status, StatusCode::OK, "{:?}", go_pass.body);
    assert_eq!((go_pass.body["passed"].as_bool(), go_pass.body["total_count"].as_u64()), (Some(true), Some(3)));
    assert!(check(&go_pass.body, "forbid").is_null());
    let go_fail = submit(GO_EXERCISE, "go", "package exercise\n\nfunc Add(a, b int) int {\n\treturn a - b\n}\n").await;
    assert_eq!((go_fail.body["passed"].as_bool(), go_fail.body["passed_count"].as_u64()), (Some(false), Some(1)));
    let output = go_fail.body["tests"][0]["output"].as_str().unwrap();
    assert!(output.contains("Add(1, 2) = -1, want 3"), "{output}");
    let go_vet = submit(
        GO_EXERCISE,
        "go",
        "package exercise\n\nimport \"fmt\"\n\nfunc Add(a, b int) int {\n\t_ = fmt.Sprintf(\"%d\", \"x\")\n\treturn a + b\n}\n",
    )
    .await;
    assert_eq!((go_vet.body["passed"].as_bool(), go_vet.body["passed_count"].as_u64()), (Some(false), Some(2)));
    assert_eq!(check(&go_vet.body, "lint")["passed"], false, "{:?}", go_vet.body);

    // The solved exercise counts once, with the right language.
    let solved =
        "SELECT count(*)::bigint AS n FROM submissions WHERE user_id = $1 AND passed AND language IN ('rust', 'go')";
    assert_eq!(count(&app, solved, user_id(&app, &cookie).await).await, 2);

    // Today's plan counts the latest one as the day's code, like any lesson
    // exercise: solved, since an attempt at it today passed.
    let plan = app.call("GET", "/api/daily", None, Some(&cookie), false).await;
    let code = &plan.body["code"];
    assert_eq!(
        (code["kind"].as_str(), code["slug"].as_str(), code["path"].as_str()),
        (Some("exercise"), Some(GO_EXERCISE), Some("/learn/lang/syntax/loops"))
    );
    assert_eq!((code["attempted"].as_bool(), code["passed"].as_bool()), (Some(true), Some(true)));
}

#[tokio::test]
async fn program_languages_are_refused_where_they_are_not_offered() {
    let Some(app) = test_app().await else { return };
    let (cookie, _) = app.register().await;
    let submit = |kind: &str, target: &str, language: &str| {
        let body = json!({"target_kind": kind, "target_slug": target, "language": language, "code": "x"});
        app.call("POST", "/api/submissions", Some(body), Some(&cookie), true)
    };
    for (kind, target, language, status, why) in [
        ("problem", "add-two", "rust", StatusCode::UNPROCESSABLE_ENTITY, "rust is not offered for this problem"),
        ("exercise", RUST_EXERCISE, "go", StatusCode::UNPROCESSABLE_ENTITY, "go is not offered for this exercise"),
        (
            "exercise",
            RUST_EXERCISE,
            "python",
            StatusCode::UNPROCESSABLE_ENTITY,
            "python is not offered for this exercise",
        ),
        ("exercise", "basics/intro/hello#add", "rust", StatusCode::UNPROCESSABLE_ENTITY, "rust is not offered"),
        ("exercise", "lang/syntax/loops#nope", "rust", StatusCode::NOT_FOUND, "exercise not found"),
    ] {
        let r = submit(kind, target, language).await;
        assert_eq!(r.status, status, "{why}: {:?}", r.body);
        assert!(r.body["message"].as_str().unwrap_or("").contains(why), "{why}: {:?}", r.body);
    }

    // Without a builder the exercise says so, with no retry hint.
    let features = app.call("GET", "/api/features", None, None, false).await;
    assert_eq!(features.body["compiled_exercises"], false);
    let r = submit("exercise", RUST_EXERCISE, "rust").await;
    assert_eq!(r.status, StatusCode::SERVICE_UNAVAILABLE, "{:?}", r.body);
    assert_eq!(r.body["message"], "Rust and Go exercises are not available on this server.");
    assert!(r.headers.get(header::RETRY_AFTER).is_none());
    let rows = "SELECT count(*)::bigint AS n FROM submissions WHERE user_id = $1";
    assert_eq!(count(&app, rows, user_id(&app, &cookie).await).await, 0, "nothing is recorded");
}

#[tokio::test]
async fn function_exercise_replies_are_unchanged() {
    let Some(app) = test_app().await else { return };
    if grader().is_none() {
        return;
    }
    let (cookie, _) = app.register().await;
    let body = json!({"target_kind": "exercise", "target_slug": "basics/intro/hello#add", "language": "python",
        "code": "def add(a, b):\n    return a + b\n"});
    let r = app.call("POST", "/api/submissions", Some(body), Some(&cookie), true).await;
    assert_eq!(r.status, StatusCode::OK, "{:?}", r.body);
    assert_eq!((r.body["passed_count"].as_u64(), r.body["total_count"].as_u64()), (Some(2), Some(2)));
    assert_eq!((&r.body["diagnostics"], &r.body["checks"]), (&json!([]), &json!([])));
    for t in r.body["tests"].as_array().unwrap() {
        let keys: Vec<&str> = t.as_object().unwrap().keys().map(String::as_str).collect();
        assert_eq!(keys, ["index", "passed", "error", "ms"]);
    }
    assert_eq!(r.body["results"][0], json!({"i": 0, "p": true, "e": null}));
}

/// `PUT /api/progress/lessons/.../position` with `heading`.
async fn reach(app: &TestApp, cookie: &str, lesson: &str, heading: &str) -> Res {
    let path = format!("/api/progress/lessons/{lesson}/position");
    app.call("PUT", &path, Some(json!({ "heading": heading })), Some(cookie), true).await
}

/// The reading position: only level-2 headings of the lesson, only forward,
/// and only an advance 20 seconds after the one before counts as reading.
#[tokio::test]
async fn the_reading_position_moves_forward_and_counts_paced_reading() {
    let Some(app) = test_app().await else { return };
    let (cookie, _) = app.register().await;
    let id = user_id(&app, &cookie).await;
    let hello = "basics/intro/hello";
    let sections_read = "SELECT coalesce(sum(sections_read), 0)::bigint AS n FROM study_days WHERE user_id = $1";
    let active_days = "SELECT count(*)::bigint AS n FROM activity_days WHERE user_id = $1";

    let path = format!("/api/progress/lessons/{hello}/position");
    let no_csrf = app.call("PUT", &path, Some(json!({"heading": "section-one"})), Some(&cookie), false).await;
    assert_eq!(no_csrf.status, StatusCode::FORBIDDEN);
    assert_eq!(reach(&app, &cookie, hello, "no-such-heading").await.status, StatusCode::UNPROCESSABLE_ENTITY);
    let detail = reach(&app, &cookie, hello, "a-detail").await;
    assert_eq!(
        detail.status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "a level-3 heading is not a section: {:?}",
        detail.body
    );
    assert_eq!(reach(&app, &cookie, "basics/intro/nope", "section-one").await.status, StatusCode::NOT_FOUND);
    let progress = app.call("GET", "/api/progress", None, Some(&cookie), false).await;
    assert_eq!((&progress.body["positions"], &progress.body["in_progress_slugs"]), (&json!({}), &json!([])));

    // The first report starts the lesson. It comes as the lesson is opened,
    // so it is not reading yet.
    let first = reach(&app, &cookie, hello, "section-one").await;
    assert_eq!(first.status, StatusCode::OK, "{:?}", first.body);
    assert_eq!(
        first.body,
        json!({"heading": "section-one", "sections_reached": 1, "sections_total": 2, "advanced": true, "counted": false})
    );
    let progress = app.call("GET", "/api/progress", None, Some(&cookie), false).await;
    assert_eq!(progress.body["in_progress_slugs"], json!([hello]));
    assert_eq!(progress.body["positions"], json!({ hello: "section-one" }));
    assert_eq!((count(&app, sections_read, id).await, count(&app, active_days, id).await), (0, 0));
    let plan = app.call("GET", "/api/daily", None, Some(&cookie), false).await;
    let lesson = &plan.body["lesson"];
    assert_eq!(lesson["continue_at"], json!({"id": "section-one", "title": "Section one"}));
    assert_eq!((&lesson["sections_reached"], &lesson["sections_total"]), (&json!(1), &json!(2)));
    assert_eq!(lesson["done"], false, "no section counted as read yet");
    let (left, next) = (lesson["minutes_left"].as_u64().unwrap(), lesson["next_section_minutes"].as_u64().unwrap());
    assert!((1..=10).contains(&left) && (1..=left).contains(&next), "{lesson:?}");

    // The same heading again moves nothing.
    let again = reach(&app, &cookie, hello, "section-one").await;
    assert_eq!((&again.body["advanced"], &again.body["counted"]), (&json!(false), &json!(false)));

    // Twenty seconds on, the next section counts: for today and the streak.
    exec(&app, "UPDATE lesson_progress SET read_position_at = now() - interval '21 seconds' WHERE user_id = $1", id)
        .await;
    let read = reach(&app, &cookie, hello, "check-yourself").await;
    assert_eq!(
        read.body,
        json!({"heading": "check-yourself", "sections_reached": 2, "sections_total": 2, "advanced": true, "counted": true})
    );
    assert_eq!((count(&app, sections_read, id).await, count(&app, active_days, id).await), (1, 1));

    // Backwards is ignored, however long it has been.
    exec(&app, "UPDATE lesson_progress SET read_position_at = now() - interval '1 hour' WHERE user_id = $1", id).await;
    let back = reach(&app, &cookie, hello, "section-one").await;
    assert_eq!(back.status, StatusCode::OK);
    assert_eq!((&back.body["heading"], &back.body["advanced"]), (&json!("check-yourself"), &json!(false)));
    assert_eq!(count(&app, sections_read, id).await, 1);

    let plan = app.call("GET", "/api/daily", None, Some(&cookie), false).await;
    let lesson = &plan.body["lesson"];
    assert_eq!(lesson["continue_at"], json!({"id": "check-yourself", "title": "Check yourself"}));
    assert_eq!(lesson["sections_reached"], 2);
    assert_eq!(lesson["minutes_left"], lesson["next_section_minutes"], "the last section is the rest of the lesson");
    assert_eq!(lesson["done"], true, "a section read today");
    assert!(lesson["minutes_left"].as_u64().unwrap() < left, "{lesson:?}");

    // Quick advances move the position without counting.
    exec(&app, "UPDATE lesson_progress SET read_position = NULL, read_position_at = now() WHERE user_id = $1", id)
        .await;
    let quick = reach(&app, &cookie, hello, "check-yourself").await;
    assert_eq!((&quick.body["advanced"], &quick.body["counted"]), (&json!(true), &json!(false)));
    assert_eq!(count(&app, sections_read, id).await, 1);

    // A heading the lesson no longer has reads as no position.
    exec(&app, "UPDATE lesson_progress SET read_position = 'a-removed-heading' WHERE user_id = $1", id).await;
    let progress = app.call("GET", "/api/progress", None, Some(&cookie), false).await;
    assert_eq!(progress.body["positions"], json!({}));
    let plan = app.call("GET", "/api/daily", None, Some(&cookie), false).await;
    assert_eq!(
        (&plan.body["lesson"]["continue_at"], &plan.body["lesson"]["sections_reached"]),
        (&Value::Null, &json!(0))
    );
    let fresh = reach(&app, &cookie, hello, "section-one").await;
    assert_eq!((&fresh.body["heading"], &fresh.body["advanced"]), (&json!("section-one"), &json!(true)));
}

/// The first advance counts once the lesson has been open 20 seconds; a
/// finished lesson stays finished; the lesson status and the position are
/// kept apart; finishing a lesson ticks its path's reading step.
#[tokio::test]
async fn reading_positions_and_finished_lessons() {
    let Some(app) = test_app().await else { return };
    let (cookie, _) = app.register().await;
    let id = user_id(&app, &cookie).await;
    let hello = "basics/intro/hello";
    let status = |s: &'static str| {
        let path = format!("/api/progress/lessons/{hello}");
        let (app, cookie) = (&app, &cookie);
        async move { app.call("PUT", &path, Some(json!({ "status": s })), Some(cookie), true).await }
    };

    // Opened 30 seconds ago: the first section counts.
    assert_eq!(status("in_progress").await.status, StatusCode::OK);
    exec(&app, "UPDATE lesson_progress SET created_at = now() - interval '30 seconds' WHERE user_id = $1", id).await;
    let first = reach(&app, &cookie, hello, "section-one").await;
    assert_eq!((&first.body["advanced"], &first.body["counted"]), (&json!(true), &json!(true)));

    // Finishing keeps the position; the position never un-finishes it.
    assert_eq!(status("completed").await.status, StatusCode::OK);
    let progress = app.call("GET", "/api/progress", None, Some(&cookie), false).await;
    assert_eq!(progress.body["positions"], json!({ hello: "section-one" }));
    exec(&app, "UPDATE lesson_progress SET read_position_at = now() - interval '1 minute' WHERE user_id = $1", id)
        .await;
    let later = reach(&app, &cookie, hello, "check-yourself").await;
    assert_eq!((&later.body["advanced"], &later.body["counted"]), (&json!(true), &json!(true)));
    let progress = app.call("GET", "/api/progress", None, Some(&cookie), false).await;
    assert_eq!(progress.body["completed_slugs"], json!([hello]));
    assert_eq!(progress.body["in_progress_slugs"], json!([]));
    assert_eq!(progress.body["positions"], json!({ hello: "check-yourself" }));
    assert_eq!(status("in_progress").await.status, StatusCode::OK);
    let progress = app.call("GET", "/api/progress", None, Some(&cookie), false).await;
    assert_eq!(progress.body["positions"], json!({ hello: "check-yourself" }), "the status upsert keeps it");

    // A finished elective lesson ticks that elective's step, not the core one.
    let (cookie, _) = app.register().await;
    let enrol = app.call("PUT", "/api/electives/lang", Some(json!({"enrolled": true})), Some(&cookie), true).await;
    assert_eq!(enrol.status, StatusCode::OK);
    let plan = app.call("GET", "/api/daily", None, Some(&cookie), false).await;
    assert_eq!((&plan.body["lesson"]["done"], &plan.body["electives"][0]["done"]), (&json!(false), &json!(false)));
    let done = app
        .call(
            "PUT",
            "/api/progress/lessons/lang/syntax/variables",
            Some(json!({"status": "completed"})),
            Some(&cookie),
            true,
        )
        .await;
    assert_eq!(done.status, StatusCode::OK);
    let plan = app.call("GET", "/api/daily", None, Some(&cookie), false).await;
    assert_eq!(plan.body["electives"][0]["slug"], "lang/syntax/loops");
    assert_eq!((&plan.body["lesson"]["done"], &plan.body["electives"][0]["done"]), (&json!(false), &json!(true)));
}

/// The pace: the planned weekly hours, and the study minutes of the last 28
/// days as hours a week (over fewer days for a learner who began since).
#[tokio::test]
async fn the_pace_compares_planned_and_actual_hours() {
    let Some(app) = test_app().await else { return };
    let (cookie, _) = app.register().await;
    let id = user_id(&app, &cookie).await;
    let remaining =
        app.call("GET", "/api/roadmap", None, Some(&cookie), false).await.body["remaining_hours"].as_f64().unwrap();
    assert!(remaining > 0.0);
    let pace = || async { app.call("GET", "/api/daily", None, Some(&cookie), false).await.body["pace"].clone() };
    let tenth = |x: f64| (x * 10.0).round() / 10.0;
    let close = |a: &Value, b: f64| (a.as_f64().unwrap() - b).abs() < 0.051;

    let p = pace().await;
    assert_eq!(p["planned_hours_per_week"], 8.0);
    assert_eq!((&p["actual_hours_per_week"], &p["weeks_at_actual"]), (&Value::Null, &Value::Null));
    assert!(close(&p["remaining_hours"], remaining) && close(&p["weeks_at_planned"], tenth(remaining / 8.0)), "{p:?}");

    // 504 minutes in the last four weeks, and an older day outside them.
    exec(
        &app,
        "INSERT INTO study_days (user_id, day, minutes) VALUES \
           ($1, (now() AT TIME ZONE 'UTC')::date - 40, 90), \
           ($1, (now() AT TIME ZONE 'UTC')::date - 27, 204), \
           ($1, (now() AT TIME ZONE 'UTC')::date - 1, 300)",
        id,
    )
    .await;
    let p = pace().await;
    assert_eq!(p["measured_days"], 28);
    assert!(close(&p["actual_hours_per_week"], 2.1), "{p:?}");
    assert!(close(&p["weeks_at_actual"], tenth(remaining / 2.1)), "{p:?}");

    // A learner who began 14 days ago is measured over two weeks.
    let (cookie, _) = app.register().await;
    let id = user_id(&app, &cookie).await;
    exec(
        &app,
        "INSERT INTO study_days (user_id, day, minutes) VALUES ($1, (now() AT TIME ZONE 'UTC')::date - 13, 240)",
        id,
    )
    .await;
    let set = app.call("PATCH", "/api/auth/me", Some(json!({"weekly_hours": 4})), Some(&cookie), true).await;
    assert_eq!(set.status, StatusCode::OK, "{:?}", set.body);
    let p = app.call("GET", "/api/daily", None, Some(&cookie), false).await.body["pace"].clone();
    assert_eq!((&p["measured_days"], &p["planned_hours_per_week"]), (&json!(14), &json!(4.0)));
    assert!(close(&p["actual_hours_per_week"], 2.0), "{p:?}");
    assert!(close(&p["weeks_at_planned"], tenth(remaining / 4.0)), "{p:?}");
}

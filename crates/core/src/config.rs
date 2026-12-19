//! Configuration is loaded exactly once from the environment and validated
//! eagerly. A misconfigured deploy fails at boot with a clear message rather
//! than at the first request that touches the missing value.
use std::time::Duration;

use secrecy::{ExposeSecret, SecretString};

/// S3-compatible storage for the audio editions (a Railway bucket).
#[derive(Debug, Clone)]
pub struct AudioStorage {
    pub endpoint: String,
    pub bucket: String,
    pub region: String,
    /// `AUDIO_S3_URL_STYLE=path` for stores that do not support
    /// virtual-host addressing (MinIO in tests); Railway's does.
    pub path_style: bool,
    pub access_key_id: String,
    pub secret_access_key: SecretString,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Signups {
    Open,
    Invite,
}

#[derive(Debug, Clone)]
pub struct Config {
    /// Address the HTTP server binds to. Railway injects `PORT`.
    pub bind_addr: String,
    pub database_url: SecretString,
    /// Connections this replica may hold (`DATABASE_POOL_MAX`, default 20).
    /// Replicas × this must stay under Postgres's `max_connections` with
    /// headroom; boot checks and warns (see `state::check_connection_budget`).
    pub database_pool_max: u32,
    /// Public origin of the app, e.g. `https://ascend.up.railway.app`. Used for
    /// CSRF origin checks and cookie `Secure` flag decisions.
    pub public_origin: String,
    /// Hosts that answer only with a permanent redirect to `public_origin`
    /// (`REDIRECT_HOSTS`, comma-separated): the platform's own domain and
    /// `www` once a custom domain is canonical. The CSRF check accepts one
    /// origin, so the app must be used through one host.
    pub redirect_hosts: Vec<String>,
    /// Who may create an account (`SIGNUPS`): `open` (default) or `invite`
    /// (a valid invite code is required; see `auth::invites`).
    pub signups: Signups,
    /// Bearer token for the operator API (`/api/admin`, `ADMIN_TOKEN`, 32+
    /// characters). Unset disables it.
    pub admin_token: Option<SecretString>,
    /// Where the audio editions live (`AUDIO_S3_*`); unset hides audio.
    pub audio: Option<AudioStorage>,
    pub cookie_secure: bool,
    pub session_ttl: Duration,
    /// Sessions unused for this long are signed out (`SESSION_IDLE_DAYS`).
    pub session_idle: Duration,
    pub ai: AiConfig,
    pub log_json: bool,
    pub env: Environment,
    /// Header set by the trusted reverse proxy that carries the real client
    /// IP (Railway: `x-real-ip`). `None` means use the socket address. Never
    /// trust `X-Forwarded-For` blindly: its first entry is client-controlled.
    pub client_ip_header: Option<String>,
    /// Where the grader's WebAssembly runtimes live (`GRADER_DIR`; the image
    /// sets `/opt/ascend/grader`, `make grader` fills `runtimes/grader`).
    pub grader_dir: std::path::PathBuf,
    /// Grading runs at once (`GRADER_SLOTS`); default half the cores, 1–4.
    pub grader_slots: Option<usize>,
    /// The grading service (`GRADER_URL`, e.g. `http://grader.railway.internal:8080`).
    /// When set, submissions are graded there instead of in this process.
    pub grader_url: Option<String>,
    /// Shared secret for the grading service (`GRADER_TOKEN`).
    pub grader_token: Option<SecretString>,
    /// Where Rust and Go are compiled (`BUILDER_*`). Optional everywhere:
    /// without a builder those exercises say they are unavailable.
    pub builder: BuilderConfig,
    /// Pwned Passwords range API for screening new passwords
    /// (`PWNED_PASSWORDS_URL`; empty disables the check).
    pub pwned_passwords_url: Option<String>,
    pub email: EmailConfig,
    /// `CONTACT_EMAIL`: shown on the privacy page for data requests.
    pub contact_email: Option<String>,
    /// Push notifications for the daily reminder (`VAPID_*`); unset turns
    /// them off.
    pub push: Option<PushConfig>,
}

/// The VAPID key pair push messages are signed with (RFC 8292). Generate one
/// with `ascend-api --generate-vapid-keys`.
#[derive(Debug, Clone)]
pub struct PushConfig {
    /// `VAPID_PUBLIC_KEY`: the uncompressed P-256 public key, base64url.
    pub public_key: String,
    /// `VAPID_PRIVATE_KEY`: the private scalar, base64url.
    pub private_key: SecretString,
    /// `VAPID_SUBJECT`: how a push service can reach the operator, a
    /// `mailto:` or `https:` URL. Default: the public origin.
    pub subject: String,
}

/// The Rust and Go builder: the builder service (`BUILDER_URL` with
/// `BUILDER_TOKEN`), else an in-process builder over a prepared workspace
/// (`BUILDER_DIR`, `make builder`).
#[derive(Debug, Clone)]
pub struct BuilderConfig {
    /// `BUILDER_DIR`, default `runtimes/builder` (the image may set
    /// `/opt/ascend/builder`). Used only without `BUILDER_URL`.
    pub dir: std::path::PathBuf,
    /// Builds at once in process (`BUILDER_SLOTS`); default half the cores, 1–4.
    pub slots: Option<usize>,
    /// The builder service (`BUILDER_URL`, e.g. `http://builder.railway.internal:8080`).
    pub url: Option<String>,
    /// Its bearer token (`BUILDER_TOKEN`), required with the URL.
    pub token: Option<SecretString>,
}

impl Default for BuilderConfig {
    fn default() -> Self {
        Self { dir: "runtimes/builder".into(), slots: None, url: None, token: None }
    }
}

/// Outgoing email (password resets, address verification) via Resend.
#[derive(Debug, Clone)]
pub struct EmailConfig {
    /// `RESEND_API_KEY`. Without it, development logs messages and
    /// production reports account recovery as unavailable.
    pub resend_api_key: Option<SecretString>,
    /// `EMAIL_FROM`, e.g. `Ascend <noreply@example.com>`, on a domain
    /// verified with the provider. Required when a key is set.
    pub from: Option<String>,
    /// `RESEND_BASE_URL`, for tests.
    pub base_url: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Environment {
    Development,
    Production,
}

#[derive(Debug, Clone)]
pub struct AiConfig {
    /// `None` disables every AI feature gracefully (the UI shows a notice).
    pub api_key: Option<SecretString>,
    pub model: String,
    pub base_url: String,
    /// Per-user, per-day output-token ceiling. Free product; this is the fuse.
    pub daily_output_token_budget: i64,
    /// Per-user, per-day ceiling on *billed* input tokens: cache writes
    /// count 1.25x and cache reads 0.1x (large lessons and editor contents
    /// make input the bigger share of cost).
    pub daily_input_token_budget: i64,
    pub daily_request_budget: i32,
    pub request_timeout: Duration,
}

#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    #[error("missing required environment variable {0}")]
    Missing(&'static str),
    #[error("invalid value for {name}: {reason}")]
    Invalid { name: &'static str, reason: String },
}

fn var(name: &'static str) -> Result<String, ConfigError> {
    std::env::var(name).map_err(|_| ConfigError::Missing(name))
}

fn var_or(name: &'static str, default: &str) -> String {
    std::env::var(name).unwrap_or_else(|_| default.to_string())
}

fn parse_or<T: std::str::FromStr>(name: &'static str, default: T) -> Result<T, ConfigError>
where
    T::Err: std::fmt::Display,
{
    match std::env::var(name) {
        Ok(raw) => raw.parse::<T>().map_err(|e| ConfigError::Invalid { name, reason: e.to_string() }),
        Err(_) => Ok(default),
    }
}

impl Config {
    pub fn from_env() -> Result<Self, ConfigError> {
        let env = match var_or("APP_ENV", "development").as_str() {
            "production" | "prod" => Environment::Production,
            _ => Environment::Development,
        };
        let port = parse_or::<u16>("PORT", 8080)?;
        let host = var_or("HOST", "0.0.0.0");
        let public_origin = var_or("PUBLIC_ORIGIN", &format!("http://localhost:{port}"));
        let cookie_secure = parse_or::<bool>("COOKIE_SECURE", public_origin.starts_with("https://"))?;
        let session_ttl_days = parse_or::<u64>("SESSION_TTL_DAYS", 30)?;
        let session_idle_days = parse_or::<u64>("SESSION_IDLE_DAYS", 14)?;

        let api_key = std::env::var("ANTHROPIC_API_KEY").ok().filter(|k| !k.trim().is_empty()).map(SecretString::from);
        let push = push_from_env(&public_origin)?;

        let cfg = Self {
            bind_addr: format!("{host}:{port}"),
            database_url: SecretString::from(var("DATABASE_URL")?),
            database_pool_max: parse_or::<u32>("DATABASE_POOL_MAX", 20)?.max(2),
            public_origin,
            signups: match var_or("SIGNUPS", "open").trim().to_ascii_lowercase().as_str() {
                "open" => Signups::Open,
                "invite" => Signups::Invite,
                other => {
                    return Err(ConfigError::Invalid {
                        name: "SIGNUPS",
                        reason: format!("{other:?}: use open or invite"),
                    });
                }
            },
            audio: match (
                std::env::var("AUDIO_S3_ENDPOINT").ok().filter(|v| !v.trim().is_empty()),
                std::env::var("AUDIO_S3_BUCKET").ok().filter(|v| !v.trim().is_empty()),
                std::env::var("AUDIO_S3_ACCESS_KEY_ID").ok().filter(|v| !v.trim().is_empty()),
                std::env::var("AUDIO_S3_SECRET_ACCESS_KEY").ok().filter(|v| !v.trim().is_empty()),
            ) {
                (Some(endpoint), Some(bucket), Some(access_key_id), Some(secret)) => Some(AudioStorage {
                    endpoint,
                    bucket,
                    region: var_or("AUDIO_S3_REGION", "auto"),
                    path_style: var_or("AUDIO_S3_URL_STYLE", "virtual-host") == "path",
                    access_key_id,
                    secret_access_key: SecretString::from(secret),
                }),
                _ => None,
            },
            admin_token: std::env::var("ADMIN_TOKEN").ok().filter(|t| !t.trim().is_empty()).map(SecretString::from),
            redirect_hosts: std::env::var("REDIRECT_HOSTS")
                .unwrap_or_default()
                .split(',')
                .map(|h| h.trim().to_ascii_lowercase())
                .filter(|h| !h.is_empty())
                .collect(),
            cookie_secure,
            session_ttl: Duration::from_secs(session_ttl_days * 86_400),
            session_idle: Duration::from_secs(session_idle_days * 86_400),
            ai: AiConfig {
                api_key,
                model: var_or("AI_MODEL", "claude-opus-5-5"),
                base_url: var_or("ANTHROPIC_BASE_URL", "https://api.anthropic.com"),
                daily_output_token_budget: parse_or::<i64>("AI_DAILY_OUTPUT_TOKENS", 60_000)?,
                daily_input_token_budget: parse_or::<i64>("AI_DAILY_INPUT_TOKENS", 2_000_000)?,
                daily_request_budget: parse_or::<i32>("AI_DAILY_REQUESTS", 120)?,
                request_timeout: Duration::from_secs(parse_or::<u64>("AI_TIMEOUT_SECS", 180)?),
            },
            log_json: parse_or::<bool>("LOG_JSON", env == Environment::Production)?,
            env,
            client_ip_header: std::env::var("CLIENT_IP_HEADER")
                .ok()
                .map(|h| h.trim().to_ascii_lowercase())
                .filter(|h| !h.is_empty()),
            grader_dir: var_or("GRADER_DIR", "runtimes/grader").into(),
            grader_url: std::env::var("GRADER_URL").ok().filter(|u| !u.trim().is_empty()),
            grader_token: std::env::var("GRADER_TOKEN").ok().filter(|t| !t.trim().is_empty()).map(SecretString::from),
            builder: BuilderConfig {
                dir: var_or("BUILDER_DIR", "runtimes/builder").into(),
                slots: std::env::var("BUILDER_SLOTS")
                    .ok()
                    .map(|v| v.parse::<usize>().ok().filter(|n| *n > 0))
                    .map(|n| {
                        n.ok_or(ConfigError::Invalid {
                            name: "BUILDER_SLOTS",
                            reason: "must be a positive integer".into(),
                        })
                    })
                    .transpose()?,
                url: std::env::var("BUILDER_URL").ok().filter(|u| !u.trim().is_empty()),
                token: std::env::var("BUILDER_TOKEN").ok().filter(|t| !t.trim().is_empty()).map(SecretString::from),
            },
            pwned_passwords_url: Some(var_or("PWNED_PASSWORDS_URL", "https://api.pwnedpasswords.com"))
                .filter(|u| !u.trim().is_empty()),
            contact_email: std::env::var("CONTACT_EMAIL").ok().filter(|c| c.contains('@')),
            email: EmailConfig {
                resend_api_key: std::env::var("RESEND_API_KEY")
                    .ok()
                    .filter(|k| !k.trim().is_empty())
                    .map(SecretString::from),
                from: std::env::var("EMAIL_FROM").ok().filter(|f| !f.trim().is_empty()),
                base_url: std::env::var("RESEND_BASE_URL").ok().filter(|u| !u.trim().is_empty()),
            },
            grader_slots: std::env::var("GRADER_SLOTS").ok().map(|v| v.parse()).transpose().map_err(|_| {
                ConfigError::Invalid { name: "GRADER_SLOTS", reason: "must be a positive integer".into() }
            })?,
            push,
        };
        cfg.validate()?;
        Ok(cfg)
    }

    fn validate(&self) -> Result<(), ConfigError> {
        if !self.database_url.expose_secret().starts_with("postgres") {
            return Err(ConfigError::Invalid { name: "DATABASE_URL", reason: "must be a postgres:// URL".into() });
        }
        if self.grader_url.is_some() && self.grader_token.is_none() {
            return Err(ConfigError::Invalid { name: "GRADER_TOKEN", reason: "required with GRADER_URL".into() });
        }
        if self.builder.url.is_some() && self.builder.token.is_none() {
            return Err(ConfigError::Invalid { name: "BUILDER_TOKEN", reason: "required with BUILDER_URL".into() });
        }
        if self.email.resend_api_key.is_some() && self.email.from.is_none() {
            return Err(ConfigError::Invalid {
                name: "EMAIL_FROM",
                reason: "required with RESEND_API_KEY (an address on a domain verified with Resend)".into(),
            });
        }
        if self.admin_token.as_ref().is_some_and(|t| t.expose_secret().len() < 32) {
            return Err(ConfigError::Invalid { name: "ADMIN_TOKEN", reason: "must be at least 32 characters".into() });
        }
        if let Some(push) = &self.push {
            check_push(push, self.env)?;
        }
        if self.env == Environment::Production && !self.cookie_secure {
            return Err(ConfigError::Invalid {
                name: "COOKIE_SECURE",
                reason: "must be true in production (set PUBLIC_ORIGIN to an https:// URL)".into(),
            });
        }
        Ok(())
    }

    pub fn is_production(&self) -> bool {
        self.env == Environment::Production
    }
}

/// `VAPID_PUBLIC_KEY` and `VAPID_PRIVATE_KEY` come as a pair: both or
/// neither.
fn push_from_env(public_origin: &str) -> Result<Option<PushConfig>, ConfigError> {
    let set = |name| std::env::var(name).ok().map(|v| v.trim().to_string()).filter(|v| !v.is_empty());
    let generate = "generate a pair with `ascend-api --generate-vapid-keys`";
    match (set("VAPID_PUBLIC_KEY"), set("VAPID_PRIVATE_KEY")) {
        (Some(public_key), Some(private_key)) => Ok(Some(PushConfig {
            public_key,
            private_key: SecretString::from(private_key),
            subject: set("VAPID_SUBJECT").unwrap_or_else(|| public_origin.to_string()),
        })),
        (None, None) => Ok(None),
        (Some(_), None) => Err(ConfigError::Invalid {
            name: "VAPID_PRIVATE_KEY",
            reason: format!("required with VAPID_PUBLIC_KEY ({generate})"),
        }),
        (None, Some(_)) => Err(ConfigError::Invalid {
            name: "VAPID_PUBLIC_KEY",
            reason: format!("required with VAPID_PRIVATE_KEY ({generate})"),
        }),
    }
}

/// The pair must be a valid P-256 key pair, and the subject a way to reach
/// the operator: `mailto:` or `https:` (`http:` too outside production, for
/// a local origin).
fn check_push(push: &PushConfig, env: Environment) -> Result<(), ConfigError> {
    crate::webpush::Vapid::from_base64(push.private_key.expose_secret(), &push.public_key)
        .map_err(|e| ConfigError::Invalid { name: "VAPID_PRIVATE_KEY", reason: e.to_string() })?;
    let subject = push.subject.as_str();
    let ok = subject.starts_with("mailto:")
        || subject.starts_with("https://")
        || (env == Environment::Development && subject.starts_with("http://"));
    if !ok {
        return Err(ConfigError::Invalid {
            name: "VAPID_SUBJECT",
            reason: "must be a mailto: or https:// URL (it defaults to PUBLIC_ORIGIN)".into(),
        });
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pair() -> PushConfig {
        let (public_key, private) = crate::webpush::generate_keys();
        PushConfig { public_key, private_key: SecretString::from(private), subject: "mailto:ops@example.com".into() }
    }

    #[test]
    fn a_vapid_pair_must_be_valid_and_match() {
        assert!(check_push(&pair(), Environment::Production).is_ok());
        let mut swapped = pair();
        swapped.public_key = pair().public_key;
        assert!(matches!(
            check_push(&swapped, Environment::Production),
            Err(ConfigError::Invalid { name: "VAPID_PRIVATE_KEY", .. })
        ));
        let mut malformed = pair();
        malformed.private_key = SecretString::from("not-a-key".to_string());
        assert!(check_push(&malformed, Environment::Development).is_err());
    }

    #[test]
    fn the_vapid_subject_must_reach_the_operator() {
        let mut p = pair();
        p.subject = "http://localhost:8080".into();
        assert!(check_push(&p, Environment::Development).is_ok());
        assert!(matches!(
            check_push(&p, Environment::Production),
            Err(ConfigError::Invalid { name: "VAPID_SUBJECT", .. })
        ));
        p.subject = "https://ascend.engineering".into();
        assert!(check_push(&p, Environment::Production).is_ok());
        p.subject = "ops@example.com".into();
        assert!(check_push(&p, Environment::Development).is_err());
    }
}

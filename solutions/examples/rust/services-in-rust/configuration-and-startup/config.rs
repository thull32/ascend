use std::collections::HashMap;
use std::fmt::Display;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::num::NonZeroU32;
use std::str::FromStr;
use std::time::Duration;

use axum::http::Uri;
use secrecy::{ExposeSecret, SecretString};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Environment {
    Development,
    Production,
}

impl FromStr for Environment {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "development" => Ok(Environment::Development),
            "production" => Ok(Environment::Production),
            _ => Err("expected development or production".to_string()),
        }
    }
}

/// The grading service: a URL and its token, or neither.
#[derive(Debug)]
pub struct GraderConfig {
    pub url: Uri,
    pub token: SecretString,
}

#[derive(Debug)]
pub struct Config {
    pub env: Environment,
    pub bind_addr: SocketAddr,
    pub database_url: SecretString,
    pub pool_max: NonZeroU32,
    pub request_timeout: Duration,
    pub grader: Option<GraderConfig>,
}

#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    #[error("{0} is required")]
    Missing(&'static str),
    #[error("{name}: {reason}")]
    Invalid { name: &'static str, reason: String },
}

/// A variable's value; empty or blank counts as unset.
fn get(lookup: &impl Fn(&str) -> Option<String>, name: &'static str) -> Option<String> {
    lookup(name).filter(|v| !v.trim().is_empty())
}

/// Optional, but must parse when present. Never use it for a secret:
/// the error quotes the value.
fn parse<T>(
    lookup: &impl Fn(&str) -> Option<String>,
    name: &'static str,
) -> Result<Option<T>, ConfigError>
where
    T: FromStr,
    T::Err: Display,
{
    get(lookup, name)
        .map(|raw| {
            raw.trim().parse::<T>().map_err(|e| ConfigError::Invalid {
                name,
                reason: format!("{raw:?}: {e}"),
            })
        })
        .transpose()
}

impl Config {
    pub fn from_env() -> Result<Config, ConfigError> {
        Config::from_lookup(|name| std::env::var(name).ok())
    }

    pub fn from_lookup(lookup: impl Fn(&str) -> Option<String>) -> Result<Config, ConfigError> {
        let env = parse(&lookup, "APP_ENV")?.unwrap_or(Environment::Development);
        let host = parse(&lookup, "HOST")?.unwrap_or(IpAddr::V4(Ipv4Addr::UNSPECIFIED));
        let port = parse(&lookup, "PORT")?.unwrap_or(8080);
        let database_url = SecretString::from(
            get(&lookup, "DATABASE_URL").ok_or(ConfigError::Missing("DATABASE_URL"))?,
        );
        if !database_url.expose_secret().starts_with("postgres://") {
            return Err(ConfigError::Invalid {
                name: "DATABASE_URL",
                reason: "must be a postgres:// URL".into(),
            });
        }
        let pool_max =
            parse(&lookup, "DATABASE_POOL_MAX")?.unwrap_or(const { NonZeroU32::new(10).unwrap() });
        let request_timeout =
            Duration::from_secs(parse(&lookup, "REQUEST_TIMEOUT_SECS")?.unwrap_or(30));
        let grader = match (
            parse::<Uri>(&lookup, "GRADER_URL")?,
            get(&lookup, "GRADER_TOKEN"),
        ) {
            (Some(url), Some(token)) => Some(GraderConfig {
                url,
                token: SecretString::from(token),
            }),
            (None, None) => None,
            (Some(_), None) => {
                return Err(ConfigError::Invalid {
                    name: "GRADER_TOKEN",
                    reason: "required with GRADER_URL".into(),
                });
            }
            (None, Some(_)) => {
                return Err(ConfigError::Invalid {
                    name: "GRADER_URL",
                    reason: "GRADER_TOKEN is set but GRADER_URL is not".into(),
                });
            }
        };
        if env == Environment::Production && grader.is_none() {
            return Err(ConfigError::Missing("GRADER_URL"));
        }
        Ok(Config {
            env,
            bind_addr: SocketAddr::new(host, port),
            database_url,
            pool_max,
            request_timeout,
            grader,
        })
    }
}

fn main() {
    let base = [("DATABASE_URL", "postgres://app:hunter2@db:5432/app")];
    let cases: [&[(&str, &str)]; 5] = [
        &[("PORT", "80800")],
        &[("APP_ENV", "prodution")],
        &[("REQUEST_TIMEOUT_SECS", "30s")],
        &[("GRADER_URL", "http://grader.internal:8080")],
        &[
            ("GRADER_URL", "http://grader.internal:8080"),
            ("GRADER_TOKEN", "9f2c41d7e0b5a8c3"),
            ("HOST", "127.0.0.1"),
        ],
    ];
    for case in cases {
        let vars: HashMap<&str, &str> = base.iter().chain(case).copied().collect();
        match Config::from_lookup(|name| vars.get(name).map(|v| v.to_string())) {
            Ok(config) => println!("{config:#?}"),
            Err(e) => println!("configuration error: {e}"),
        }
    }
}

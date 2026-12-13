use std::fmt;
use std::str::FromStr;
use std::time::Duration;

/// A secret value. Its `Debug` never shows the value; `expose` is the only
/// way to read it. Leave it as it is.
pub struct Secret(String);

impl Secret {
    pub fn new(value: String) -> Secret {
        Secret(value)
    }

    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Secret([REDACTED])")
    }
}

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

#[derive(Debug)]
pub struct Grader {
    pub url: String,
    pub token: Secret,
}

#[derive(Debug)]
pub struct Config {
    pub env: Environment,
    pub port: u16,
    pub request_timeout: Duration,
    pub database_url: Secret,
    pub admin_token: Option<Secret>,
    pub grader: Option<Grader>,
}

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum ConfigError {
    #[error("{0} is required")]
    Missing(&'static str),
    #[error("invalid {name}: {reason}")]
    Invalid { name: &'static str, reason: String },
}

/// A variable's value; empty or blank counts as unset.
fn get(lookup: &impl Fn(&str) -> Option<String>, name: &'static str) -> Option<String> {
    lookup(name).filter(|v| !v.trim().is_empty())
}

/// Optional, but must parse when present. Not for secrets: the reason
/// quotes the value.
fn parse<T>(
    lookup: &impl Fn(&str) -> Option<String>,
    name: &'static str,
) -> Result<Option<T>, ConfigError>
where
    T: FromStr,
    T::Err: fmt::Display,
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

/// Builds the configuration from `lookup`, which returns a variable's value
/// (`std::env::var(name).ok()` in production, a map in tests).
pub fn from_lookup(lookup: impl Fn(&str) -> Option<String>) -> Result<Config, ConfigError> {
    let env = parse(&lookup, "APP_ENV")?.unwrap_or(Environment::Development);
    let port = parse(&lookup, "PORT")?.unwrap_or(8080);
    let request_timeout =
        Duration::from_secs(parse(&lookup, "REQUEST_TIMEOUT_SECS")?.unwrap_or(30));
    let database_url = get(&lookup, "DATABASE_URL")
        .map(Secret::new)
        .ok_or(ConfigError::Missing("DATABASE_URL"))?;

    let admin_token = get(&lookup, "ADMIN_TOKEN").map(Secret::new);
    if let Some(token) = &admin_token
        && token.expose().len() < 32
    {
        return Err(ConfigError::Invalid {
            name: "ADMIN_TOKEN",
            reason: "must be at least 32 characters".to_string(),
        });
    }

    let grader = match (get(&lookup, "GRADER_URL"), get(&lookup, "GRADER_TOKEN")) {
        (Some(url), Some(token)) => Some(Grader {
            url,
            token: Secret::new(token),
        }),
        (None, None) => None,
        (Some(_), None) => {
            return Err(ConfigError::Invalid {
                name: "GRADER_TOKEN",
                reason: "required with GRADER_URL".to_string(),
            });
        }
        (None, Some(_)) => {
            return Err(ConfigError::Invalid {
                name: "GRADER_URL",
                reason: "GRADER_TOKEN is set without it".to_string(),
            });
        }
    };

    Ok(Config {
        env,
        port,
        request_timeout,
        database_url,
        admin_token,
        grader,
    })
}

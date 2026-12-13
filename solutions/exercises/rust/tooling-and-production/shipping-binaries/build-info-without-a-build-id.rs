//! What this binary is, for the `/version` endpoint and the `User-Agent`
//! header on outgoing calls. CI builds the release image with
//! `--build-arg APP_VERSION=1.4.2 --build-arg APP_COMMIT=$GITHUB_SHA`, and the
//! Dockerfile turns each `ARG` (default `""`) into an `ENV` for `cargo build`.

pub const SERVICE: &str = "jobqueue";

#[derive(Debug, PartialEq, Eq)]
pub struct BuildInfo {
    pub version: &'static str,
    pub commit: Option<&'static str>,
}

/// A build argument nobody passed arrives as `""`: treat it as absent.
const fn non_empty(value: Option<&'static str>) -> Option<&'static str> {
    match value {
        Some(v) if !v.is_empty() => Some(v),
        _ => None,
    }
}

impl BuildInfo {
    pub const fn from_parts(version: Option<&'static str>, commit: Option<&'static str>) -> Self {
        let version = match non_empty(version) {
            Some(v) => v,
            None => "dev",
        };
        BuildInfo {
            version,
            commit: non_empty(commit),
        }
    }

    /// The first seven characters of the commit, as `git log --oneline` shows
    /// it, or `unknown` when the build did not say.
    pub fn short_commit(&self) -> &'static str {
        match self.commit {
            Some(commit) => commit.get(..7).unwrap_or(commit),
            None => "unknown",
        }
    }

    /// `jobqueue/1.4.2 (3f9c2ab)`
    pub fn user_agent(&self) -> String {
        format!("{SERVICE}/{} ({})", self.version, self.short_commit())
    }
}

/// This binary's build, fixed at compile time.
pub const BUILD: BuildInfo =
    BuildInfo::from_parts(option_env!("APP_VERSION"), option_env!("APP_COMMIT"));

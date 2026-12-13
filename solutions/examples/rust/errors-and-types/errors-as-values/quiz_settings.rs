use std::collections::HashMap;
use std::num::{NonZeroUsize, ParseIntError};
use std::time::Duration;

#[derive(Debug)]
pub enum SettingsError {
    Missing(&'static str),
    Parse(ParseIntError),
}
impl From<ParseIntError> for SettingsError {
    fn from(e: ParseIntError) -> Self {
        SettingsError::Parse(e)
    }
}
#[derive(Debug)]
pub struct Settings {
    pub url: String,
    pub pool: u32,
    pub workers: NonZeroUsize,
    pub timeout: Duration,
}

pub fn settings(env: &HashMap<String, String>) -> Result<Settings, SettingsError> {
    let url = env.get("DATABASE_URL").ok_or(SettingsError::Missing("DATABASE_URL"))?;
    let pool = env.get("POOL_SIZE").map_or(Ok(10), |v| v.parse())?;
    let workers = std::thread::available_parallelism()
        .unwrap_or(const { NonZeroUsize::new(1).unwrap() });
    let timeout = Duration::from_secs(env["TIMEOUT_SECS"].parse()?);
    Ok(Settings { url: url.clone(), pool, workers, timeout })
}

fn main() {
    let env = HashMap::from([("DATABASE_URL".to_string(), "postgres://x".to_string())]);
    println!("{:?}", settings(&env));
}

use anyhow::{Context, Result, bail, ensure};
use std::io;

/// Where settings files come from (a configuration service, in production).
pub trait Source {
    fn fetch(&self, name: &str) -> io::Result<String>;
}

#[derive(Debug, PartialEq, Eq)]
pub struct Settings {
    pub workers: u32,
    pub queue: String,
}

/// Fetches and parses the settings file `name`.
///
/// # Errors
///
/// Fails if the file cannot be fetched or is not valid.
pub fn load(source: &impl Source, name: &str) -> Result<Settings> {
    let text = source
        .fetch(name)
        .with_context(|| format!("fetching settings `{name}`"))?;
    parse(&text).with_context(|| format!("parsing settings `{name}`"))
}

fn parse(text: &str) -> Result<Settings> {
    let mut workers = None;
    let mut queue = None;
    for (i, line) in text.lines().enumerate() {
        let n = i + 1;
        let Some((key, value)) = line.split_once('=') else {
            bail!("line {n}: expected `key = value`");
        };
        match key.trim() {
            "workers" => {
                let parsed = value
                    .trim()
                    .parse::<u32>()
                    .with_context(|| format!("line {n}: `workers` must be a whole number"))?;
                workers = Some(parsed);
            }
            "queue" => queue = Some(value.trim().to_string()),
            other => bail!("line {n}: unknown key `{other}`"),
        }
    }
    let workers = workers.context("`workers` is not set")?;
    ensure!(workers > 0, "`workers` must be at least 1");
    let queue = queue.context("`queue` is not set")?;
    Ok(Settings { workers, queue })
}

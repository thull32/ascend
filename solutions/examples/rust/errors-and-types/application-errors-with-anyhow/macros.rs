// aux: the behaviour of bail!, ensure! and anyhow! summarised in the lesson's macro table
use anyhow::{Result, anyhow, bail, ensure};
use std::io;

#[derive(Debug, thiserror::Error)]
#[error("export rejected")]
pub struct Rejected;

fn check(max_files: usize) -> Result<()> {
    ensure!(max_files > 0);
    Ok(())
}

fn unknown(key: &str) -> Result<()> {
    bail!("unknown key `{key}`")
}

fn main() {
    println!("ensure! without a message: {}", check(0).unwrap_err());
    println!("bail!: {}", unknown("colour").unwrap_err());
    let typed = anyhow!(Rejected);
    println!("anyhow!(typed) is Rejected: {}", typed.is::<Rejected>());
    let text = anyhow!("export {} rejected", "x");
    println!("anyhow!(format) is String: {}", text.is::<String>());
    let io = anyhow::Error::new(io::Error::from(io::ErrorKind::TimedOut));
    println!("Error::new(io) is io::Error: {}", io.is::<io::Error>());
}

use anyhow::Context;

fn main() -> anyhow::Result<()> {
    let port: u16 = std::env::var("PORT")
        .unwrap_or_else(|_| "8080".to_string())
        .parse()
        .context("PORT should be a TCP port number")?;
    println!("binding to port {port}");
    Ok(())
}

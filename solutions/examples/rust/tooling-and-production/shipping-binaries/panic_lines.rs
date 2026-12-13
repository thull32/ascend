// aux: the panicking program behind the debug-info backtrace comparison
#[inline(never)]
fn parse_port(raw: &str) -> u16 {
    raw.parse().expect("PORT should be a number")
}

fn main() {
    let raw = std::env::args().nth(1).unwrap_or_default();
    println!("{}", parse_port(&raw));
}

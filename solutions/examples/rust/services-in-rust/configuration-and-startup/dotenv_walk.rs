fn main() {
    match dotenvy::dotenv() {
        Ok(path) => println!("loaded {}", path.display()),
        Err(e) => println!("no .env file: {e}"),
    }
    for name in ["DATABASE_URL", "APP_ENV"] {
        println!("{name} = {:?}", std::env::var(name).ok());
    }
}

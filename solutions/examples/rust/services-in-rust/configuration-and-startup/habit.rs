use axum::Router;
use axum::routing::post;

#[derive(Debug)]
struct Config {
    database_url: String,
    payments_api_key: String,
    port: String,
}

fn load_config() -> Config {
    Config {
        database_url: std::env::var("DATABASE_URL").unwrap(),
        payments_api_key: std::env::var("PAYMENTS_API_KEY").unwrap_or_default(),
        port: std::env::var("PORT").unwrap_or("8080".to_string()),
    }
}

async fn charge() -> String {
    // Read where it is used, like os.environ.get in a Django view.
    let timeout_secs: u64 = std::env::var("PAYMENTS_TIMEOUT_SECS")
        .unwrap_or("5".to_string())
        .parse()
        .unwrap_or(5);
    format!("charged (payment timeout {timeout_secs}s)\n")
}

async fn refund() -> String {
    let limit: u64 = std::env::var("REFUND_LIMIT_CENTS")
        .unwrap()
        .parse()
        .unwrap();
    format!("refunded up to {limit} cents\n")
}

#[tokio::main]
async fn main() {
    dotenvy::dotenv().ok();
    tracing_subscriber::fmt().without_time().init();
    let config = load_config();
    tracing::info!("starting with {config:?}");
    let app = Router::new()
        .route("/charge", post(charge))
        .route("/refund", post(refund));
    let addr = format!("127.0.0.1:{}", config.port);
    let listener = tokio::net::TcpListener::bind(addr).await.unwrap();
    axum::serve(listener, app).await.unwrap();
}

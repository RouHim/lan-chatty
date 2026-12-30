//! lan-chatty: LAN party chat with polls. Single binary, plain HTTP, SQLite
//! inside the container. Run with docker run --rm -p 47811:47811 lan-chatty

mod api;
mod chat;
mod db;
mod http;
mod polls;
mod sse;
mod static_files;
mod users;
mod validate;

use api::AppState;
use db::Db;
use std::net::TcpListener;
use std::path::Path;
use std::sync::Arc;

const DEFAULT_PORT: u16 = 47811;
const DEFAULT_DB_PATH: &str = "/data/chat.db";
const DEFAULT_LOG_LEVEL: &str = "info";

struct Config {
    port: u16,
    db_path: String,
    log_level: String,
}

fn config_from_env() -> Config {
    let port = std::env::var("PORT")
        .ok()
        .and_then(|v| v.parse::<u16>().ok())
        .unwrap_or(DEFAULT_PORT);
    let db_path =
        std::env::var("LAN_CHATTY_DB_PATH").unwrap_or_else(|_| DEFAULT_DB_PATH.to_string());
    let log_level =
        std::env::var("LAN_CHATTY_LOG").unwrap_or_else(|_| DEFAULT_LOG_LEVEL.to_string());
    Config {
        port,
        db_path,
        log_level,
    }
}

fn init_tracing(level: &str) {
    let parsed = match level.to_ascii_lowercase().as_str() {
        "trace" => Some(tracing::Level::TRACE),
        "debug" => Some(tracing::Level::DEBUG),
        "info" => Some(tracing::Level::INFO),
        "warn" => Some(tracing::Level::WARN),
        "error" => Some(tracing::Level::ERROR),
        _ => None,
    };
    tracing_subscriber::fmt()
        .with_max_level(parsed.unwrap_or(tracing::Level::INFO))
        .init();
    if parsed.is_none() {
        tracing::warn!(
            value = level,
            "unknown LAN_CHATTY_LOG level, falling back to info"
        );
    }
}

fn build_state(db_path: &str) -> Result<Arc<AppState>, String> {
    if let Some(parent) = Path::new(db_path).parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("cannot create data directory {}: {e}", parent.display()))?;
    }
    let db = Db::open(db_path).map_err(|e| format!("cannot open database {db_path}: {e}"))?;
    Ok(Arc::new(AppState::new(db)))
}

pub fn serve(state: Arc<AppState>, listener: TcpListener) {
    for stream in listener.incoming() {
        match stream {
            Ok(s) => {
                let state = Arc::clone(&state);
                std::thread::spawn(move || api::serve_connection(state, s));
            }
            Err(e) => tracing::error!(error = %e, "accept failed"),
        }
    }
}

fn main() {
    let config = config_from_env();
    init_tracing(&config.log_level);
    let state = match build_state(&config.db_path) {
        Ok(s) => s,
        Err(e) => {
            tracing::error!(error = %e, "startup failed");
            std::process::exit(1);
        }
    };
    let listener = match TcpListener::bind(("0.0.0.0", config.port)) {
        Ok(l) => l,
        Err(e) => {
            tracing::error!(port = config.port, error = %e, "cannot bind port");
            std::process::exit(1);
        }
    };
    tracing::info!(port = config.port, db_path = %config.db_path, "lan-chatty listening");
    serve(state, listener);
}

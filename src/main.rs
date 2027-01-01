//! lan-chatty: LAN party chat with polls. Single binary, plain HTTP, SQLite
//! inside the container. Run with docker run --rm -p 47811:47811 lan-chatty

mod api;
mod chat;
mod db;
mod files;
mod http;
mod images;
mod polls;
mod sse;
mod static_files;
mod users;
mod validate;

use api::AppState;
use db::Db;
use files::FileStore;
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
    files_dir: Option<String>,
}

fn parse_config(
    port: Option<String>,
    db_path: Option<String>,
    log_level: Option<String>,
    files_dir: Option<String>,
) -> Config {
    let port = port
        .and_then(|v| v.parse::<u16>().ok())
        .unwrap_or(DEFAULT_PORT);
    let db_path = db_path.unwrap_or_else(|| DEFAULT_DB_PATH.to_string());
    let log_level = log_level.unwrap_or_else(|| DEFAULT_LOG_LEVEL.to_string());
    Config {
        port,
        db_path,
        log_level,
        files_dir,
    }
}

fn config_from_env() -> Config {
    parse_config(
        std::env::var("PORT").ok(),
        std::env::var("LAN_CHATTY_DB_PATH").ok(),
        std::env::var("LAN_CHATTY_LOG").ok(),
        std::env::var("LAN_CHATTY_FILES_DIR").ok(),
    )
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

fn build_state(db_path: &str, files_dir: Option<&str>) -> Result<Arc<AppState>, String> {
    if let Some(parent) = Path::new(db_path).parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("cannot create data directory {}: {e}", parent.display()))?;
    }
    let db = Db::open(db_path).map_err(|e| format!("cannot open database {db_path}: {e}"))?;
    let storage_dir = match Path::new(db_path).parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent.to_path_buf(),
        _ => std::path::PathBuf::from("."),
    };
    let state = AppState::new(db).with_image_storage_dir(storage_dir);
    let state = match files_dir {
        Some(directory) => {
            let files = FileStore::open(Path::new(directory))
                .map_err(|e| format!("cannot open files directory {directory}: {e}"))?;
            state.with_files(files)
        }
        None => state,
    };
    Ok(Arc::new(state))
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
    let state = match build_state(&config.db_path, config.files_dir.as_deref()) {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn given_no_env_when_parsing_config_then_defaults() {
        let c = parse_config(None, None, None, None);
        assert_eq!(c.port, DEFAULT_PORT);
        assert_eq!(c.db_path, DEFAULT_DB_PATH);
        assert_eq!(c.log_level, DEFAULT_LOG_LEVEL);
    }

    #[test]
    fn given_valid_env_when_parsing_config_then_overrides_applied() {
        let c = parse_config(
            Some("8080".to_string()),
            Some("/tmp/party.db".to_string()),
            Some("debug".to_string()),
            None,
        );
        assert_eq!(c.port, 8080);
        assert_eq!(c.db_path, "/tmp/party.db");
        assert_eq!(c.log_level, "debug");
    }

    #[test]
    fn given_unparsable_port_when_parsing_config_then_falls_back_to_default() {
        let c = parse_config(Some("not-a-port".to_string()), None, None, None);
        assert_eq!(c.port, DEFAULT_PORT);
    }
}

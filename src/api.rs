//! HTTP routing and request handlers. Owns the shared AppState and ApiError.

use crate::db::{Db, MessageRow, PollRow};
use crate::http::{Request, Response, read_request, write_response};
use crate::sse::Hub;
use crate::static_files::{APP_JS, INDEX_HTML, STYLE_CSS};
use crate::users::OnlineUsers;
use crate::{chat, polls};
use serde::Serialize;
use std::io::Write;
use std::net::TcpStream;
use std::sync::{Arc, Mutex};
use std::time::Duration;

const HISTORY_LIMIT: i64 = 100;
const SSE_PING_SECS: u64 = 5;

pub struct AppState {
    pub db: Mutex<Db>,
    pub hub: Hub,
    pub users: OnlineUsers,
}

impl AppState {
    pub fn new(db: Db) -> AppState {
        AppState {
            db: Mutex::new(db),
            hub: Hub::new(),
            users: OnlineUsers::new(),
        }
    }

    pub fn with_db<R>(&self, f: impl FnOnce(&Db) -> Result<R, ApiError>) -> Result<R, ApiError> {
        let db = self
            .db
            .lock()
            .map_err(|_| ApiError::internal("db lock poisoned"))?;
        f(&db)
    }
}

pub struct ApiError {
    pub status: u16,
    pub message: String,
}

impl ApiError {
    pub fn bad_request(message: impl Into<String>) -> ApiError {
        ApiError {
            status: 400,
            message: message.into(),
        }
    }
    pub fn forbidden(message: impl Into<String>) -> ApiError {
        ApiError {
            status: 403,
            message: message.into(),
        }
    }
    pub fn not_found(message: impl Into<String>) -> ApiError {
        ApiError {
            status: 404,
            message: message.into(),
        }
    }
    pub fn internal(message: impl Into<String>) -> ApiError {
        ApiError {
            status: 500,
            message: message.into(),
        }
    }
    pub fn method_not_allowed() -> ApiError {
        ApiError {
            status: 405,
            message: "method not allowed".into(),
        }
    }
    fn to_response(&self) -> Response {
        Response::error_json(self.status, &self.message)
    }
}

impl From<crate::db::StoreError> for ApiError {
    fn from(e: crate::db::StoreError) -> ApiError {
        use crate::db::StoreError::*;
        match e {
            PollNotFound => ApiError::not_found("poll not found"),
            PollClosed => ApiError::forbidden("poll is closed"),
            OptionOutOfRange => ApiError::bad_request("option index out of range"),
            Sql(err) => ApiError::internal(format!("database error: {err}")),
            Serialize(err) => ApiError::internal(format!("stored JSON is corrupt: {err}")),
            TooManyOptions => ApiError::bad_request(format!(
                "poll allows at most {} options",
                crate::validate::MAX_TOTAL_OPTIONS
            )),
        }
    }
}

#[derive(Serialize)]
struct State {
    messages: Vec<MessageRow>,
    polls: Vec<PollRow>,
    users: Vec<String>,
}

#[derive(serde::Deserialize)]
struct MessagePayload {
    author: String,
    text: String,
}

#[derive(serde::Deserialize)]
struct PollPayload {
    author: String,
    title: String,
    options: Vec<String>,
    #[serde(default)]
    multi: bool,
}

#[derive(serde::Deserialize)]
struct OptionPayload {
    option: String,
}

#[derive(serde::Deserialize)]
struct VotePayload {
    author: String,
    option_index: i64,
}

#[derive(serde::Deserialize)]
struct AuthorPayload {
    author: String,
}

fn parse_body<T: serde::de::DeserializeOwned>(req: &Request) -> Result<T, ApiError> {
    serde_json::from_slice(&req.body)
        .map_err(|e| ApiError::bad_request(format!("invalid JSON body: {e}")))
}

fn path_segments(path: &str) -> Vec<&str> {
    path.split('/').filter(|s| !s.is_empty()).collect()
}

fn poll_id_from(segments: &[&str]) -> Result<i64, ApiError> {
    segments
        .get(2)
        .and_then(|s| s.parse::<i64>().ok())
        .ok_or_else(|| ApiError::bad_request("invalid poll id"))
}

fn broadcast_users(state: &Arc<AppState>) {
    let names = state.users.names();
    state.hub.broadcast_json("users", &names);
}

fn announce(state: &Arc<AppState>, text: &str) {
    if let Err(e) = chat::post_system_message(state, text) {
        tracing::warn!(error = %e.message, "failed to persist system message");
    }
}

fn handle_sse(state: &Arc<AppState>, req: &Request, stream: &mut TcpStream) -> std::io::Result<()> {
    let session = req.query.get("session").cloned().unwrap_or_default();
    let name = match req.query.get("name") {
        Some(n) => match crate::validate::validate_name(n) {
            Ok(valid) => valid,
            Err(e) => return write_response(stream, &Response::error_json(400, &e)),
        },
        None => return write_response(stream, &Response::error_json(400, "missing name")),
    };
    let head =
        "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-cache\r\n\r\n";
    stream
        .write_all(head.as_bytes())
        .and_then(|_| stream.flush())?;
    // subscribe before registering so the joining client also receives the users event
    let (id, rx) = state.hub.subscribe();
    let (generation, joined, renamed_from) = state.users.register(&session, &name);
    if let Some(old) = &renamed_from {
        announce(state, &format!("{old} left the party"));
    }
    if joined {
        announce(state, &format!("{name} joined the party"));
    }
    // the names list only changes on a real transition; reconnects stay silent
    if joined || renamed_from.is_some() {
        broadcast_users(state);
    }
    tracing::debug!(%session, %name, "sse client connected");

    loop {
        match rx.recv_timeout(Duration::from_secs(SSE_PING_SECS)) {
            Ok(frame) => {
                if stream
                    .write_all(frame.as_bytes())
                    .and_then(|_| stream.flush())
                    .is_err()
                {
                    break;
                }
            }
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                if stream
                    .write_all(b": ping\n\n")
                    .and_then(|_| stream.flush())
                    .is_err()
                {
                    break;
                }
            }
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
        }
    }
    state.hub.unsubscribe(id);
    let left = state.users.unregister_if(&session, generation);
    if left {
        announce(state, &format!("{name} left the party"));
        broadcast_users(state);
    }
    tracing::debug!(%session, "sse client disconnected");
    Ok(())
}

fn route(state: &Arc<AppState>, req: &Request, segments: &[&str]) -> Result<Response, ApiError> {
    match (req.method.as_str(), segments) {
        ("GET", []) => Ok(Response::new(200, "text/html; charset=utf-8", INDEX_HTML)),
        ("GET", ["app.js"]) => Ok(Response::new(200, "text/javascript; charset=utf-8", APP_JS)),
        ("GET", ["style.css"]) => Ok(Response::new(200, "text/css; charset=utf-8", STYLE_CSS)),
        ("GET", ["api", "state"]) => {
            let messages =
                state.with_db(|db| db.last_messages(HISTORY_LIMIT).map_err(ApiError::from))?;
            let polls = state.with_db(|db| db.list_polls().map_err(ApiError::from))?;
            let users = state.users.names();
            Ok(Response::json(
                200,
                &State {
                    messages,
                    polls,
                    users,
                },
            ))
        }
        ("POST", ["api", "messages"]) => {
            let payload: MessagePayload = parse_body(req)?;
            let msg = chat::post_message(state, &payload.author, &payload.text)?;
            Ok(Response::json(201, &msg))
        }
        ("POST", ["api", "polls"]) => {
            let payload: PollPayload = parse_body(req)?;
            let poll = polls::create_poll(
                state,
                &payload.author,
                &payload.title,
                &payload.options,
                payload.multi,
            )?;
            Ok(Response::json(201, &poll))
        }
        ("POST", ["api", "polls", _, "options"]) => {
            let poll_id = poll_id_from(segments)?;
            let payload: OptionPayload = parse_body(req)?;
            let poll = polls::add_option(state, poll_id, &payload.option)?;
            Ok(Response::json(200, &poll))
        }
        ("POST", ["api", "polls", _, "vote"]) => {
            let poll_id = poll_id_from(segments)?;
            let payload: VotePayload = parse_body(req)?;
            let poll = polls::vote_on_poll(state, poll_id, &payload.author, payload.option_index)?;
            Ok(Response::json(200, &poll))
        }
        ("POST", ["api", "polls", _, "close"]) => {
            let poll_id = poll_id_from(segments)?;
            let payload: AuthorPayload = parse_body(req)?;
            let poll = polls::close_poll(state, poll_id, &payload.author)?;
            Ok(Response::json(200, &poll))
        }
        ("DELETE", ["api", "polls", _]) => {
            let poll_id = poll_id_from(segments)?;
            let author = req
                .query
                .get("author")
                .cloned()
                .ok_or_else(|| ApiError::bad_request("missing author"))?;
            polls::delete_poll(state, poll_id, &author)?;
            Ok(Response::json(
                200,
                &serde_json::json!({ "deleted": poll_id }),
            ))
        }
        (_, ["api", ..]) => Err(ApiError::method_not_allowed()),
        _ => Err(ApiError::not_found("unknown route")),
    }
}

pub fn handle(state: &Arc<AppState>, req: &Request, stream: &mut TcpStream) -> std::io::Result<()> {
    let segments = path_segments(&req.path);
    if req.method == "GET" && segments == ["api", "events"] {
        return handle_sse(state, req, stream);
    }
    let response = match route(state, req, &segments) {
        Ok(r) => r,
        Err(e) => e.to_response(),
    };
    write_response(stream, &response)
}

pub fn serve_connection(state: Arc<AppState>, mut stream: TcpStream) {
    match read_request(&mut stream) {
        Ok(Some(req)) => {
            let span = tracing::info_span!("request", method = %req.method, path = %req.path);
            let _guard = span.enter();
            if let Err(e) = handle(&state, &req, &mut stream) {
                tracing::warn!(error = %e, "error handling request");
            }
        }
        Ok(None) => {}
        Err(e) => tracing::warn!(error = %e, "error reading request"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::Db;
    use std::io::Read;
    use std::net::{TcpListener, TcpStream};

    fn start_test_server() -> (std::net::SocketAddr, Arc<AppState>) {
        let state = Arc::new(AppState::new(
            Db::in_memory().unwrap_or_else(|e| panic!("{e}")),
        ));
        let listener = TcpListener::bind("127.0.0.1:0").unwrap_or_else(|e| panic!("{e}"));
        let addr = listener.local_addr().unwrap_or_else(|e| panic!("{e}"));
        let st = Arc::clone(&state);
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                match stream {
                    Ok(s) => {
                        let st = Arc::clone(&st);
                        std::thread::spawn(move || serve_connection(st, s));
                    }
                    Err(_) => break,
                }
            }
        });
        (addr, state)
    }

    fn http(addr: std::net::SocketAddr, raw: &str) -> String {
        let mut s = TcpStream::connect(addr).unwrap_or_else(|e| panic!("{e}"));
        s.write_all(raw.as_bytes())
            .unwrap_or_else(|e| panic!("{e}"));
        let mut out = String::new();
        s.read_to_string(&mut out).unwrap_or_else(|e| panic!("{e}"));
        out
    }

    fn post(addr: std::net::SocketAddr, path: &str, body: &str) -> String {
        http(
            addr,
            &format!(
                "POST {path} HTTP/1.1\r\nHost: x\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{}",
                body.len(),
                body
            ),
        )
    }

    #[test]
    fn given_running_server_when_posting_message_then_it_appears_in_state() {
        let (addr, _state) = start_test_server();
        let r = post(
            addr,
            "/api/messages",
            r#"{"author":"alice","text":"hello lan"}"#,
        );
        assert!(r.starts_with("HTTP/1.1 201"), "got: {r}");
        let r = http(addr, "GET /api/state HTTP/1.1\r\nHost: x\r\n\r\n");
        assert!(r.contains("hello lan"), "got: {r}");
        assert!(r.contains("alice"));
    }

    #[test]
    fn given_empty_message_when_posting_then_400_with_error_json() {
        let (addr, _state) = start_test_server();
        let r = post(addr, "/api/messages", r#"{"author":"alice","text":"   "}"#);
        assert!(r.starts_with("HTTP/1.1 400"), "got: {r}");
        assert!(r.contains("error"));
    }

    #[test]
    fn given_invalid_json_when_posting_then_400() {
        let (addr, _state) = start_test_server();
        let r = post(addr, "/api/messages", "{not json");
        assert!(r.starts_with("HTTP/1.1 400"), "got: {r}");
    }

    #[test]
    fn given_full_poll_lifecycle_then_votes_close_and_delete_behave() {
        let (addr, _state) = start_test_server();
        let r = post(
            addr,
            "/api/polls",
            r#"{"author":"alice","title":"which game?","options":["quake","ut"]}"#,
        );
        assert!(r.starts_with("HTTP/1.1 201"), "got: {r}");

        // bob votes option 1, then changes to 0
        let r = post(
            addr,
            "/api/polls/1/vote",
            r#"{"author":"bob","option_index":1}"#,
        );
        assert!(r.starts_with("HTTP/1.1 200"), "got: {r}");
        let r = post(
            addr,
            "/api/polls/1/vote",
            r#"{"author":"bob","option_index":0}"#,
        );
        assert!(
            r.contains(r#""votes":[{"author":"bob","option_index":0}]"#),
            "got: {r}"
        );

        // non-creator cannot close
        let r = post(addr, "/api/polls/1/close", r#"{"author":"bob"}"#);
        assert!(r.starts_with("HTTP/1.1 403"), "got: {r}");
        // creator closes
        let r = post(addr, "/api/polls/1/close", r#"{"author":"alice"}"#);
        assert!(r.starts_with("HTTP/1.1 200"), "got: {r}");
        // voting on closed poll is forbidden
        let r = post(
            addr,
            "/api/polls/1/vote",
            r#"{"author":"carol","option_index":0}"#,
        );
        assert!(r.starts_with("HTTP/1.1 403"), "got: {r}");
        // non-creator cannot delete
        let r = http(
            addr,
            "DELETE /api/polls/1?author=bob HTTP/1.1\r\nHost: x\r\n\r\n",
        );
        assert!(r.starts_with("HTTP/1.1 403"), "got: {r}");
        // creator deletes
        let r = http(
            addr,
            "DELETE /api/polls/1?author=alice HTTP/1.1\r\nHost: x\r\n\r\n",
        );
        assert!(r.starts_with("HTTP/1.1 200"), "got: {r}");
        // now gone
        let r = http(addr, "GET /api/state HTTP/1.1\r\nHost: x\r\n\r\n");
        assert!(!r.contains("which game?"), "got: {r}");
    }

    #[test]
    fn given_single_option_poll_when_creating_then_400() {
        let (addr, _state) = start_test_server();
        let r = post(
            addr,
            "/api/polls",
            r#"{"author":"alice","title":"t","options":["only"]}"#,
        );
        assert!(r.starts_with("HTTP/1.1 400"), "got: {r}");
    }

    #[test]
    fn given_unknown_route_when_requesting_then_404() {
        let (addr, _state) = start_test_server();
        let r = http(addr, "GET /nope HTTP/1.1\r\nHost: x\r\n\r\n");
        assert!(r.starts_with("HTTP/1.1 404"), "got: {r}");
    }

    #[test]
    fn given_index_route_when_requesting_then_html_served() {
        let (addr, _state) = start_test_server();
        let r = http(addr, "GET / HTTP/1.1\r\nHost: x\r\n\r\n");
        assert!(r.starts_with("HTTP/1.1 200"), "got: {r}");
        assert!(r.contains("text/html"));
    }

    #[test]
    fn given_sse_client_when_message_posted_then_event_frame_received() {
        let (addr, _state) = start_test_server();
        let sse_addr = addr;
        let reader = std::thread::spawn(move || {
            let mut s = TcpStream::connect(sse_addr).unwrap_or_else(|e| panic!("{e}"));
            // bound each read so a missed event fails instead of hanging forever
            s.set_read_timeout(Some(Duration::from_millis(500)))
                .unwrap_or_else(|e| panic!("{e}"));
            s.write_all(b"GET /api/events?session=s1&name=watcher HTTP/1.1\r\nHost: x\r\n\r\n")
                .unwrap_or_else(|e| panic!("{e}"));
            let deadline = std::time::Instant::now() + Duration::from_secs(5);
            let mut buf = String::new();
            let mut chunk = [0u8; 4096];
            loop {
                match s.read(&mut chunk) {
                    Ok(0) => break,
                    Ok(n) => {
                        buf.push_str(&String::from_utf8_lossy(&chunk[..n]));
                        if buf.contains("sse hello") {
                            break;
                        }
                    }
                    Err(ref e)
                        if e.kind() == std::io::ErrorKind::WouldBlock
                            || e.kind() == std::io::ErrorKind::TimedOut =>
                    {
                        if std::time::Instant::now() > deadline {
                            break;
                        }
                    }
                    Err(_) => break,
                }
            }
            buf
        });
        // sync on registration instead of a fixed sleep: once the watcher shows up
        // in /api/state users, the SSE subscription is active
        wait_for_user(addr, "watcher");
        let r = post(
            addr,
            "/api/messages",
            r#"{"author":"alice","text":"sse hello"}"#,
        );
        assert!(r.starts_with("HTTP/1.1 201"), "got: {r}");
        let received = reader.join().unwrap_or_else(|e| panic!("{e:?}"));
        assert!(received.contains("event: message"), "got: {received}");
        assert!(received.contains("sse hello"), "got: {received}");
    }

    fn state_contains(addr: std::net::SocketAddr, needle: &str) -> bool {
        let r = http(addr, "GET /api/state HTTP/1.1\r\nHost: x\r\n\r\n");
        r.contains(needle)
    }

    fn wait_for_user(addr: std::net::SocketAddr, name: &str) {
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        loop {
            let r = http(addr, "GET /api/state HTTP/1.1\r\nHost: x\r\n\r\n");
            let body = r.split("\r\n\r\n").nth(1).unwrap_or("");
            if let Ok(v) = serde_json::from_str::<serde_json::Value>(body)
                && v["users"]
                    .as_array()
                    .map(|a| a.iter().any(|u| u.as_str() == Some(name)))
                    .unwrap_or(false)
            {
                return;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "user {name} never appeared in /api/state users"
            );
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    #[test]
    fn given_sse_client_when_connecting_then_join_system_message_persisted() {
        let (addr, _state) = start_test_server();
        let sse_addr = addr;
        let reader = std::thread::spawn(move || {
            let mut s = TcpStream::connect(sse_addr).unwrap_or_else(|e| panic!("{e}"));
            s.set_read_timeout(Some(Duration::from_secs(2)))
                .unwrap_or_else(|e| panic!("{e}"));
            s.write_all(b"GET /api/events?session=s1&name=watcher HTTP/1.1\r\nHost: x\r\n\r\n")
                .unwrap_or_else(|e| panic!("{e}"));
            let mut chunk = [0u8; 4096];
            let _ = s.read(&mut chunk);
            s
        });
        wait_for_user(addr, "watcher");
        assert!(
            state_contains(addr, "watcher joined the party"),
            "join system message missing"
        );
        let s = reader.join().unwrap_or_else(|e| panic!("{e:?}"));
        drop(s);
        // nudge with a broadcast so the server notices the dead socket immediately
        let r = post(
            addr,
            "/api/messages",
            r#"{"author":"alice","text":"nudge"}"#,
        );
        assert!(r.starts_with("HTTP/1.1 201"), "got: {r}");
        // the server notices the dead socket on the next broadcast write, or at the
        // latest on its 5s SSE ping, so wait past that backstop
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        while !state_contains(addr, "watcher left the party") {
            assert!(
                std::time::Instant::now() < deadline,
                "leave system message missing"
            );
            std::thread::sleep(Duration::from_millis(100));
        }
    }

    #[test]
    fn given_same_session_reconnecting_with_a_new_name_then_old_leaves_and_new_joins() {
        let (addr, _state) = start_test_server();
        let hold = {
            let a = addr;
            std::thread::spawn(move || {
                let mut s = TcpStream::connect(a).unwrap_or_else(|e| panic!("{e}"));
                s.set_read_timeout(Some(Duration::from_secs(2)))
                    .unwrap_or_else(|e| panic!("{e}"));
                s.write_all(b"GET /api/events?session=s1&name=alice HTTP/1.1\r\nHost: x\r\n\r\n")
                    .unwrap_or_else(|e| panic!("{e}"));
                let mut chunk = [0u8; 4096];
                let _ = s.read(&mut chunk);
                s
            })
        };
        wait_for_user(addr, "alice");
        assert!(state_contains(addr, "alice joined the party"));
        // same session id, new name, while the first connection is still open
        let second = {
            let a = addr;
            std::thread::spawn(move || {
                let mut s = TcpStream::connect(a).unwrap_or_else(|e| panic!("{e}"));
                s.set_read_timeout(Some(Duration::from_secs(2)))
                    .unwrap_or_else(|e| panic!("{e}"));
                s.write_all(b"GET /api/events?session=s1&name=bob HTTP/1.1\r\nHost: x\r\n\r\n")
                    .unwrap_or_else(|e| panic!("{e}"));
                let mut chunk = [0u8; 4096];
                let _ = s.read(&mut chunk);
                s
            })
        };
        wait_for_user(addr, "bob");
        assert!(
            state_contains(addr, "alice left the party"),
            "rename must emit the leave"
        );
        assert!(
            state_contains(addr, "bob joined the party"),
            "rename must emit the join"
        );
        drop(hold.join().unwrap_or_else(|e| panic!("{e:?}")));
        drop(second.join().unwrap_or_else(|e| panic!("{e:?}")));
    }

    #[test]
    fn given_multi_poll_when_voting_two_options_then_both_counted_and_revote_toggles_off() {
        let (addr, _state) = start_test_server();
        let r = post(
            addr,
            "/api/polls",
            r#"{"author":"alice","title":"pizza","options":["salami","hawaii"],"multi":true}"#,
        );
        assert!(r.starts_with("HTTP/1.1 201"), "got: {r}");
        assert!(r.contains("\"multi\":true"), "got: {r}");
        let r = post(
            addr,
            "/api/polls/1/vote",
            r#"{"author":"bob","option_index":0}"#,
        );
        assert!(r.starts_with("HTTP/1.1 200"), "got: {r}");
        let r = post(
            addr,
            "/api/polls/1/vote",
            r#"{"author":"bob","option_index":1}"#,
        );
        assert!(
            r.contains(
                r#""votes":[{"author":"bob","option_index":0},{"author":"bob","option_index":1}]"#
            ),
            "got: {r}"
        );
        // toggle: voting option 0 again withdraws that vote
        let r = post(
            addr,
            "/api/polls/1/vote",
            r#"{"author":"bob","option_index":0}"#,
        );
        assert!(
            r.contains(r#""votes":[{"author":"bob","option_index":1}]"#),
            "got: {r}"
        );
    }

    #[test]
    fn given_poll_created_without_multi_field_then_defaults_to_single_replace_semantics() {
        let (addr, _state) = start_test_server();
        let r = post(
            addr,
            "/api/polls",
            r#"{"author":"alice","title":"game","options":["a","b"]}"#,
        );
        assert!(r.contains("\"multi\":false"), "got: {r}");
        post(
            addr,
            "/api/polls/1/vote",
            r#"{"author":"bob","option_index":0}"#,
        );
        let r = post(
            addr,
            "/api/polls/1/vote",
            r#"{"author":"bob","option_index":1}"#,
        );
        assert!(
            r.contains(r#""votes":[{"author":"bob","option_index":1}]"#),
            "got: {r}"
        );
    }

    #[test]
    fn given_open_poll_when_posting_option_then_appended() {
        let (addr, _state) = start_test_server();
        post(
            addr,
            "/api/polls",
            r#"{"author":"alice","title":"pizza","options":["a","b"],"multi":true}"#,
        );
        let r = post(addr, "/api/polls/1/options", r#"{"option":"funghi"}"#);
        assert!(r.starts_with("HTTP/1.1 200"), "got: {r}");
        assert!(
            r.contains("\"options\":[\"a\",\"b\",\"funghi\"]"),
            "got: {r}"
        );
    }

    #[test]
    fn given_closed_poll_when_posting_option_then_403_and_blank_option_then_400() {
        let (addr, _state) = start_test_server();
        post(
            addr,
            "/api/polls",
            r#"{"author":"alice","title":"t","options":["a","b"]}"#,
        );
        post(addr, "/api/polls/1/close", r#"{"author":"alice"}"#);
        let r = post(addr, "/api/polls/1/options", r#"{"option":"c"}"#);
        assert!(r.starts_with("HTTP/1.1 403"), "got: {r}");

        let (addr2, _state2) = start_test_server();
        post(
            addr2,
            "/api/polls",
            r#"{"author":"alice","title":"t","options":["a","b"]}"#,
        );
        let r = post(addr2, "/api/polls/1/options", r#"{"option":"   "}"#);
        assert!(r.starts_with("HTTP/1.1 400"), "got: {r}");
    }

    #[test]
    fn given_wrong_method_on_api_route_then_405() {
        let (addr, _state) = start_test_server();
        let r = http(addr, "GET /api/messages HTTP/1.1\r\nHost: x\r\n\r\n");
        assert!(r.starts_with("HTTP/1.1 405"), "got: {r}");
    }

    #[test]
    fn given_non_numeric_poll_id_when_voting_then_400() {
        let (addr, _state) = start_test_server();
        let r = post(
            addr,
            "/api/polls/abc/vote",
            r#"{"author":"bob","option_index":0}"#,
        );
        assert!(r.starts_with("HTTP/1.1 400"), "got: {r}");
    }

    #[test]
    fn given_delete_without_author_query_then_400() {
        let (addr, _state) = start_test_server();
        let r = http(addr, "DELETE /api/polls/1 HTTP/1.1\r\nHost: x\r\n\r\n");
        assert!(r.starts_with("HTTP/1.1 400"), "got: {r}");
    }

    #[test]
    fn given_sse_without_name_then_400() {
        let (addr, _state) = start_test_server();
        let r = http(
            addr,
            "GET /api/events?session=s1 HTTP/1.1\r\nHost: x\r\n\r\n",
        );
        assert!(r.starts_with("HTTP/1.1 400"), "got: {r}");
        assert!(r.contains("missing name"), "got: {r}");
    }

    #[test]
    fn given_sse_with_too_long_name_then_400() {
        let (addr, _state) = start_test_server();
        let long = "x".repeat(crate::validate::MAX_NAME_LEN + 1);
        let r = http(
            addr,
            &format!("GET /api/events?session=s1&name={long} HTTP/1.1\r\nHost: x\r\n\r\n"),
        );
        assert!(r.starts_with("HTTP/1.1 400"), "got: {r}");
    }
}

//! HTTP routing and request handlers. Owns the shared AppState and ApiError.

use crate::db::{Db, MessageRow, PollRow};
use crate::files::{Download, FileError, FileInfo, FileStore};
use crate::http::{
    BodyReadError, MAX_BODY_BYTES, READ_TIMEOUT_SECS, Request, Response, read_body,
    read_request_head, write_response, write_response_head, write_response_with_headers,
};
use crate::sse::Hub;
use crate::static_files::{APP_JS, INDEX_HTML, STYLE_CSS};
use crate::users::OnlineUsers;
use crate::{chat, images, polls};
use serde::Serialize;
use std::io::{BufReader, Read, Write};
use std::net::TcpStream;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

const HISTORY_LIMIT: i64 = 100;
const SSE_PING_SECS: u64 = 5;

pub struct AppState {
    pub db: Mutex<Db>,
    pub hub: Hub,
    pub users: OnlineUsers,
    pub files: Option<FileStore>,
    pub image_storage_dir: Option<PathBuf>,
}

impl AppState {
    pub fn new(db: Db) -> AppState {
        AppState {
            db: Mutex::new(db),
            hub: Hub::new(),
            users: OnlineUsers::new(),
            files: None,
            image_storage_dir: None,
        }
    }

    pub fn with_files(mut self, files: FileStore) -> AppState {
        self.files = Some(files);
        self
    }

    pub fn with_image_storage_dir(mut self, dir: PathBuf) -> AppState {
        self.image_storage_dir = Some(dir);
        self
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

impl From<crate::files::FileError> for ApiError {
    fn from(error: crate::files::FileError) -> ApiError {
        use crate::files::FileError::*;
        let status = match &error {
            BadRequest(_) => 400,
            NotFound(_) => 404,
            Conflict(_) => 409,
            InsufficientStorage(_) => 507,
            RangeNotSatisfiable(..) => 416,
            Internal(_) => 500,
        };
        ApiError {
            status,
            message: error.to_string(),
        }
    }
}

#[derive(Serialize)]
struct State {
    messages: Vec<MessageRow>,
    polls: Vec<PollRow>,
    users: Vec<String>,
    files_enabled: bool,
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
                    files_enabled: state.files.is_some(),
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

fn file_store(state: &AppState) -> Result<&FileStore, ApiError> {
    state
        .files
        .as_ref()
        .ok_or_else(|| ApiError::not_found("unknown route"))
}

fn list_files(state: &Arc<AppState>, req: &Request) -> Result<Response, ApiError> {
    let path = req.query.get("path").map_or("", String::as_str);
    let listing = file_store(state)?.list(path).map_err(ApiError::from)?;
    Ok(Response::json(200, &listing))
}

fn upload_content_length(req: &Request) -> Result<u64, ApiError> {
    if req.headers.contains_key("transfer-encoding") {
        return Err(ApiError::bad_request(
            "chunked uploads are not supported; Content-Length is required",
        ));
    }
    let value = req.headers.get("content-length").ok_or_else(|| ApiError {
        status: 411,
        message: "a valid Content-Length header is required".to_string(),
    })?;
    if !value.bytes().all(|b| b.is_ascii_digit()) {
        return Err(ApiError::bad_request("invalid Content-Length header"));
    }
    req.content_length
        .ok_or_else(|| ApiError::bad_request("invalid Content-Length header"))
}

fn upload_file(
    state: &Arc<AppState>,
    req: &Request,
    stream: &mut BufReader<TcpStream>,
) -> Result<FileInfo, ApiError> {
    let content_length = upload_content_length(req)?;
    let name = req
        .query
        .get("name")
        .ok_or_else(|| ApiError::bad_request("missing name"))?;
    file_store(state)?
        .write_upload(name, stream, content_length)
        .map_err(ApiError::from)
}

fn upload_image(
    state: &Arc<AppState>,
    req: &Request,
    stream: &mut BufReader<TcpStream>,
) -> Result<MessageRow, ApiError> {
    let content_length = upload_content_length(req)?;
    if content_length > images::MAX_IMAGE_BYTES {
        return Err(ApiError {
            status: 413,
            message: "image must be at most 10 MiB".to_string(),
        });
    }
    let mut bytes = Vec::with_capacity(content_length as usize);
    stream
        .take(content_length)
        .read_to_end(&mut bytes)
        .map_err(|e| ApiError::internal(format!("cannot read image upload: {e}")))?;
    if bytes.len() as u64 != content_length {
        return Err(ApiError::bad_request(format!(
            "upload ended after {} of {content_length} bytes",
            bytes.len()
        )));
    }
    let author = req.query.get("author").map_or("", String::as_str);
    let caption = req.query.get("caption").map_or("", String::as_str);
    images::post_image(state, author, caption, &bytes)
}

fn handle_image_upload(
    state: &Arc<AppState>,
    req: &Request,
    stream: &mut BufReader<TcpStream>,
) -> std::io::Result<()> {
    let response = match upload_image(state, req, stream) {
        Ok(msg) => Response::json(201, &msg),
        Err(e) => e.to_response(),
    };
    write_response(stream.get_mut(), &response)
}

fn handle_image_get(
    state: &Arc<AppState>,
    stream: &mut TcpStream,
    id: &str,
) -> std::io::Result<()> {
    let id = match id.parse::<i64>() {
        Ok(id) => id,
        Err(_) => return write_response(stream, &Response::error_json(400, "invalid image id")),
    };
    let stored = match state.with_db(|db| db.image(id).map_err(ApiError::from)) {
        Ok(image) => image,
        Err(e) => return write_response(stream, &e.to_response()),
    };
    let Some(stored) = stored else {
        return write_response(stream, &Response::error_json(404, "image not found"));
    };
    let Some(format) = images::ImageFormat::from_media_type(&stored.media_type) else {
        return write_response(
            stream,
            &ApiError::internal("stored image has unknown media type").to_response(),
        );
    };
    let response = Response::new(200, format.media_type(), stored.bytes);
    let headers = [
        (
            "Content-Disposition",
            format!("inline; filename=\"image.{}\"", format.extension()),
        ),
        ("X-Content-Type-Options", "nosniff".to_string()),
        (
            "Cache-Control",
            "public, max-age=31536000, immutable".to_string(),
        ),
    ];
    write_response_with_headers(stream, &response, &headers)
}

fn handle_images(
    state: &Arc<AppState>,
    req: &Request,
    stream: &mut BufReader<TcpStream>,
    segments: &[&str],
) -> std::io::Result<()> {
    match (req.method.as_str(), segments) {
        ("POST", ["api", "images"]) => handle_image_upload(state, req, stream),
        ("GET", ["api", "images", id]) => handle_image_get(state, stream.get_mut(), id),
        (_, ["api", "images", ..]) => write_response(
            stream.get_mut(),
            &ApiError::method_not_allowed().to_response(),
        ),
        _ => write_response(
            stream.get_mut(),
            &ApiError::not_found("unknown route").to_response(),
        ),
    }
}

fn handle_upload(
    state: &Arc<AppState>,
    req: &Request,
    stream: &mut BufReader<TcpStream>,
) -> std::io::Result<()> {
    let response = match upload_file(state, req, stream) {
        Ok(info) => {
            state.hub.broadcast_json("files", &info);
            Response::json(201, &info)
        }
        Err(e) => e.to_response(),
    };
    write_response(stream.get_mut(), &response)
}

fn percent_encode(input: &str) -> String {
    let mut out = String::new();
    for byte in input.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~') {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

fn write_download(stream: &mut TcpStream, download: &mut Download) -> std::io::Result<()> {
    let mut headers = vec![
        (
            "Content-Disposition",
            format!(
                "attachment; filename*=UTF-8''{}",
                percent_encode(&download.info.name)
            ),
        ),
        ("Accept-Ranges", "bytes".to_string()),
        ("X-Content-Type-Options", "nosniff".to_string()),
    ];
    if download.partial {
        let end = download
            .start
            .checked_add(download.length)
            .and_then(|value| value.checked_sub(1))
            .ok_or_else(|| {
                std::io::Error::new(std::io::ErrorKind::InvalidData, "invalid range length")
            })?;
        headers.push((
            "Content-Range",
            format!("bytes {}-{}/{}", download.start, end, download.info.size),
        ));
    }
    let status = if download.partial { 206 } else { 200 };
    write_response_head(
        stream,
        status,
        "application/octet-stream",
        download.length,
        &headers,
    )?;
    let mut buffer = [0u8; 64 * 1024];
    let mut remaining = download.length;
    while remaining > 0 {
        let wanted = remaining.min(buffer.len() as u64) as usize;
        let count = download.reader.read(&mut buffer[..wanted])?;
        if count == 0 {
            return Err(std::io::Error::new(
                std::io::ErrorKind::UnexpectedEof,
                "download ended early",
            ));
        }
        stream.write_all(&buffer[..count])?;
        remaining -= count as u64;
    }
    stream.flush()
}

fn handle_download(
    state: &Arc<AppState>,
    req: &Request,
    stream: &mut TcpStream,
) -> std::io::Result<()> {
    let Some(store) = state.files.as_ref() else {
        return write_response(stream, &Response::error_json(404, "unknown route"));
    };
    let download = (|| {
        let path = req
            .query
            .get("path")
            .ok_or_else(|| FileError::BadRequest("missing path".to_string()))?;
        let range = req.headers.get("range").map(String::as_str);
        store.open_download(path, range)
    })();
    match download {
        Ok(mut download) => write_download(stream, &mut download),
        Err(FileError::RangeNotSatisfiable(message, total_size)) => {
            let response = Response::error_json(416, &message);
            write_response_with_headers(
                stream,
                &response,
                &[("Content-Range", format!("bytes */{total_size}"))],
            )
        }
        Err(e) => write_response(stream, &ApiError::from(e).to_response()),
    }
}

fn handle_files(
    state: &Arc<AppState>,
    req: &Request,
    stream: &mut BufReader<TcpStream>,
    segments: &[&str],
) -> std::io::Result<()> {
    if state.files.is_none() {
        return write_response(
            stream.get_mut(),
            &Response::error_json(404, "unknown route"),
        );
    }
    match (req.method.as_str(), segments) {
        ("POST", ["api", "files"]) => handle_upload(state, req, stream),
        ("GET", ["api", "files", "download"]) => handle_download(state, req, stream.get_mut()),
        ("GET", ["api", "files"]) => {
            let response = match list_files(state, req) {
                Ok(response) => response,
                Err(e) => e.to_response(),
            };
            write_response(stream.get_mut(), &response)
        }
        (_, ["api", "files", ..]) => write_response(
            stream.get_mut(),
            &ApiError::method_not_allowed().to_response(),
        ),
        _ => write_response(
            stream.get_mut(),
            &ApiError::not_found("unknown route").to_response(),
        ),
    }
}

pub fn handle(
    state: &Arc<AppState>,
    mut req: Request,
    stream: &mut BufReader<TcpStream>,
) -> std::io::Result<()> {
    let segments = path_segments(&req.path);
    if req.method == "GET" && segments == ["api", "events"] {
        return handle_sse(state, &req, stream.get_mut());
    }
    if segments.len() >= 2 && segments[0] == "api" && segments[1] == "files" {
        return handle_files(state, &req, stream, &segments);
    }
    if segments.len() >= 2 && segments[0] == "api" && segments[1] == "images" {
        return handle_images(state, &req, stream, &segments);
    }
    match read_body(stream, &req, MAX_BODY_BYTES) {
        Ok(body) => req.body = body,
        Err(BodyReadError::TooLarge) => {
            return write_response(
                stream.get_mut(),
                &Response::error_json(413, "request body too large"),
            );
        }
        Err(BodyReadError::Io(e)) => return Err(e),
    }
    let response = match route(state, &req, &segments) {
        Ok(r) => r,
        Err(e) => e.to_response(),
    };
    write_response(stream.get_mut(), &response)
}

pub fn serve_connection(state: Arc<AppState>, stream: TcpStream) {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(READ_TIMEOUT_SECS)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(READ_TIMEOUT_SECS)));
    let mut stream = BufReader::new(stream);
    match read_request_head(&mut stream) {
        Ok(Some(req)) => {
            let span = tracing::info_span!("request", method = %req.method, path = %req.path);
            let _guard = span.enter();
            if let Err(e) = handle(&state, req, &mut stream) {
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

    fn start_server(state: Arc<AppState>) -> (std::net::SocketAddr, Arc<AppState>) {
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

    fn start_test_server() -> (std::net::SocketAddr, Arc<AppState>) {
        start_server(Arc::new(AppState::new(
            Db::in_memory().unwrap_or_else(|e| panic!("{e}")),
        )))
    }

    fn start_test_server_with_files() -> (std::net::SocketAddr, Arc<AppState>, tempfile::TempDir) {
        let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
        let files = FileStore::open(dir.path()).unwrap_or_else(|e| panic!("{e}"));
        let state = Arc::new(
            AppState::new(Db::in_memory().unwrap_or_else(|e| panic!("{e}"))).with_files(files),
        );
        let (addr, state) = start_server(state);
        (addr, state, dir)
    }

    fn http_bytes(addr: std::net::SocketAddr, raw: &[u8]) -> Vec<u8> {
        let mut s = TcpStream::connect(addr).unwrap_or_else(|e| panic!("{e}"));
        s.write_all(raw).unwrap_or_else(|e| panic!("{e}"));
        let mut out = Vec::new();
        s.read_to_end(&mut out).unwrap_or_else(|e| panic!("{e}"));
        out
    }

    fn http(addr: std::net::SocketAddr, raw: &str) -> String {
        String::from_utf8(http_bytes(addr, raw.as_bytes())).unwrap_or_else(|e| panic!("{e}"))
    }

    fn response_head(response: &[u8]) -> String {
        let end = response
            .windows(4)
            .position(|w| w == b"\r\n\r\n")
            .unwrap_or(response.len());
        String::from_utf8_lossy(&response[..end]).into_owned()
    }

    fn response_body(response: &[u8]) -> &[u8] {
        response
            .windows(4)
            .position(|w| w == b"\r\n\r\n")
            .map(|position| &response[position + 4..])
            .unwrap_or(&[])
    }

    fn upload(addr: std::net::SocketAddr, encoded_name: &str, body: &[u8]) -> Vec<u8> {
        let head = format!(
            "POST /api/files?name={encoded_name} HTTP/1.1\r\nHost: x\r\nContent-Type: application/octet-stream\r\nContent-Length: {}\r\n\r\n",
            body.len()
        );
        let mut raw = head.into_bytes();
        raw.extend_from_slice(body);
        http_bytes(addr, &raw)
    }

    fn upload_image(addr: std::net::SocketAddr, query: &str, body: &[u8]) -> Vec<u8> {
        let head = format!(
            "POST /api/images?{query} HTTP/1.1\r\nHost: x\r\nContent-Type: application/octet-stream\r\nContent-Length: {}\r\n\r\n",
            body.len()
        );
        let mut raw = head.into_bytes();
        raw.extend_from_slice(body);
        http_bytes(addr, &raw)
    }

    fn json_body(response: &[u8]) -> serde_json::Value {
        serde_json::from_slice(response_body(response)).unwrap_or_else(|e| panic!("{e}"))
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
    fn given_file_routes_when_feature_is_disabled_then_404_and_state_flag_is_false() {
        let (addr, _state) = start_test_server();
        let response = http(addr, "GET /api/files HTTP/1.1\r\nHost: x\r\n\r\n");
        assert!(response.starts_with("HTTP/1.1 404"), "got: {response}");
        let state = http(addr, "GET /api/state HTTP/1.1\r\nHost: x\r\n\r\n");
        assert!(state.contains("\"files_enabled\":false"), "got: {state}");
    }

    #[test]
    fn given_file_upload_when_posting_raw_body_then_listing_and_download_round_trip() {
        let (addr, _state, _dir) = start_test_server_with_files();
        let response = upload(addr, "hello.txt", b"hello files");
        assert!(
            response.starts_with(b"HTTP/1.1 201"),
            "got: {}",
            response_head(&response)
        );

        let state = http(addr, "GET /api/state HTTP/1.1\r\nHost: x\r\n\r\n");
        assert!(state.contains("\"files_enabled\":true"), "got: {state}");
        let listing = http(addr, "GET /api/files HTTP/1.1\r\nHost: x\r\n\r\n");
        assert!(listing.starts_with("HTTP/1.1 200"), "got: {listing}");
        assert!(listing.contains("hello.txt"), "got: {listing}");
        assert!(listing.contains("\"size\":11"), "got: {listing}");

        let download = http_bytes(
            addr,
            b"GET /api/files/download?path=hello.txt HTTP/1.1\r\nHost: x\r\n\r\n",
        );
        let head = response_head(&download);
        assert!(head.starts_with("HTTP/1.1 200"), "got: {head}");
        assert!(
            head.contains("Content-Disposition: attachment"),
            "got: {head}"
        );
        assert!(
            head.contains("X-Content-Type-Options: nosniff"),
            "got: {head}"
        );
        assert!(head.contains("Accept-Ranges: bytes"), "got: {head}");
        assert_eq!(response_body(&download), b"hello files");
    }

    #[test]
    fn given_large_upload_when_body_exceeds_json_limit_then_it_streams() {
        let (addr, _state, _dir) = start_test_server_with_files();
        let body = vec![b'x'; 300_000];
        let response = upload(addr, "large.bin", &body);
        assert!(
            response.starts_with(b"HTTP/1.1 201"),
            "got: {}",
            response_head(&response)
        );
        let download = http_bytes(
            addr,
            b"GET /api/files/download?path=large.bin HTTP/1.1\r\nHost: x\r\n\r\n",
        );
        assert!(download.starts_with(b"HTTP/1.1 200"));
        assert_eq!(response_body(&download), body.as_slice());
    }

    #[test]
    fn given_range_header_when_downloading_then_206_and_exact_slice_are_returned() {
        let (addr, _state, _dir) = start_test_server_with_files();
        upload(addr, "digits.txt", b"0123456789");
        let response = http_bytes(
            addr,
            b"GET /api/files/download?path=digits.txt HTTP/1.1\r\nHost: x\r\nRange: bytes=2-5\r\n\r\n",
        );
        let head = response_head(&response);
        assert!(head.starts_with("HTTP/1.1 206"), "got: {head}");
        assert!(head.contains("Content-Range: bytes 2-5/10"), "got: {head}");
        assert_eq!(response_body(&response), b"2345");
    }

    #[test]
    fn given_duplicate_upload_when_posting_then_409_and_original_remains() {
        let (addr, _state, _dir) = start_test_server_with_files();
        upload(addr, "same.txt", b"first");
        let response = upload(addr, "same.txt", b"second");
        assert!(
            response.starts_with(b"HTTP/1.1 409"),
            "got: {}",
            response_head(&response)
        );
        let download = http_bytes(
            addr,
            b"GET /api/files/download?path=same.txt HTTP/1.1\r\nHost: x\r\n\r\n",
        );
        assert_eq!(response_body(&download), b"first");
    }

    #[test]
    fn given_missing_length_or_chunked_upload_when_posting_then_it_is_rejected() {
        let (addr, _state, _dir) = start_test_server_with_files();
        let missing = http(
            addr,
            "POST /api/files?name=x.txt HTTP/1.1\r\nHost: x\r\n\r\n",
        );
        assert!(missing.starts_with("HTTP/1.1 411"), "got: {missing}");
        let chunked = http(
            addr,
            "POST /api/files?name=x.txt HTTP/1.1\r\nHost: x\r\nTransfer-Encoding: chunked\r\n\r\n0\r\n\r\n",
        );
        assert!(chunked.starts_with("HTTP/1.1 400"), "got: {chunked}");
    }

    #[test]
    fn given_invalid_content_length_when_posting_then_400_is_returned() {
        let (addr, _state, _dir) = start_test_server_with_files();
        for value in ["+1", "abc", "-1", "", "18446744073709551616"] {
            let response = http(
                addr,
                &format!(
                    "POST /api/files?name=x.txt HTTP/1.1\r\nHost: x\r\nContent-Length: {value}\r\n\r\nx"
                ),
            );
            assert!(
                response.starts_with("HTTP/1.1 400"),
                "Content-Length {value:?}: {response}"
            );
        }
    }

    #[test]
    fn given_invalid_file_paths_when_requesting_then_they_are_rejected() {
        let (addr, _state, _dir) = start_test_server_with_files();
        let hidden = upload(addr, ".hidden", b"secret");
        assert!(hidden.starts_with(b"HTTP/1.1 400"));
        let traversal = http(
            addr,
            "GET /api/files/download?path=..%2Fsecret HTTP/1.1\r\nHost: x\r\n\r\n",
        );
        assert!(traversal.starts_with("HTTP/1.1 400"), "got: {traversal}");
    }

    #[test]
    fn given_malformed_percent_encoding_when_requesting_files_then_server_does_not_panic() {
        let (addr, _state, _dir) = start_test_server_with_files();
        let mut raw = b"GET /api/files?path=%a".to_vec();
        raw.extend_from_slice(&[0xc3, 0xa4]);
        raw.extend_from_slice(b" HTTP/1.1\r\nHost: x\r\n\r\n");
        let response = http_bytes(addr, &raw);
        assert!(
            response.starts_with(b"HTTP/1.1 404"),
            "got: {}",
            response_head(&response)
        );
        let state = http(addr, "GET /api/state HTTP/1.1\r\nHost: x\r\n\r\n");
        assert!(state.starts_with("HTTP/1.1 200"), "got: {state}");
    }

    #[test]
    fn given_invalid_range_when_downloading_then_416_or_400_is_returned() {
        let (addr, _state, _dir) = start_test_server_with_files();
        upload(addr, "digits.txt", b"0123456789");
        let unsatisfiable = http(
            addr,
            "GET /api/files/download?path=digits.txt HTTP/1.1\r\nHost: x\r\nRange: bytes=99-\r\n\r\n",
        );
        assert!(
            unsatisfiable.starts_with("HTTP/1.1 416"),
            "got: {unsatisfiable}"
        );
        assert!(
            unsatisfiable.contains("Content-Range: bytes */10"),
            "got: {unsatisfiable}"
        );
        let malformed = http(
            addr,
            "GET /api/files/download?path=digits.txt HTTP/1.1\r\nHost: x\r\nRange: items=0-1\r\n\r\n",
        );
        assert!(malformed.starts_with("HTTP/1.1 400"), "got: {malformed}");
    }

    #[test]
    fn given_valid_png_when_uploading_image_then_message_state_and_image_get_round_trip() {
        let (addr, _state) = start_test_server();
        let png = b"\x89PNG\r\n\x1a\nrest-of-png";
        let response = upload_image(addr, "author=alice&caption=party+pic", png);
        let head = response_head(&response);
        assert!(head.starts_with("HTTP/1.1 201"), "got: {head}");
        let msg = json_body(&response);
        assert_eq!(msg["author"], "alice");
        assert_eq!(msg["text"], "party pic");
        assert_eq!(msg["image"]["media_type"], "image/png");
        assert_eq!(msg["image"]["size"], png.len());
        let id = msg["id"]
            .as_i64()
            .unwrap_or_else(|| panic!("missing id: {msg}"));

        let state = http(addr, "GET /api/state HTTP/1.1\r\nHost: x\r\n\r\n");
        assert!(state.starts_with("HTTP/1.1 200"), "got: {state}");
        assert!(
            state.contains("\"image\":{\"media_type\":\"image/png\""),
            "got: {state}"
        );

        let image = http_bytes(
            addr,
            format!("GET /api/images/{id} HTTP/1.1\r\nHost: x\r\n\r\n").as_bytes(),
        );
        let image_head = response_head(&image);
        assert!(image_head.starts_with("HTTP/1.1 200"), "got: {image_head}");
        assert!(
            image_head.contains("Content-Type: image/png\r\n"),
            "got: {image_head}"
        );
        assert!(
            image_head.contains("Content-Disposition: inline; filename=\"image.png\"\r\n"),
            "got: {image_head}"
        );
        assert!(
            image_head.contains("X-Content-Type-Options: nosniff\r\n"),
            "got: {image_head}"
        );
        assert!(
            image_head.contains("Cache-Control: public, max-age=31536000, immutable\r\n"),
            "got: {image_head}"
        );
        assert_eq!(response_body(&image), png);
    }

    #[test]
    fn given_image_upload_with_bad_length_when_posting_then_rejected() {
        let (addr, _state) = start_test_server();
        let missing = http(
            addr,
            "POST /api/images?author=alice HTTP/1.1\r\nHost: x\r\n\r\n",
        );
        assert!(missing.starts_with("HTTP/1.1 411"), "got: {missing}");

        let chunked = http(
            addr,
            "POST /api/images?author=alice HTTP/1.1\r\nHost: x\r\nTransfer-Encoding: chunked\r\n\r\n0\r\n\r\n",
        );
        assert!(chunked.starts_with("HTTP/1.1 400"), "got: {chunked}");

        let oversized = http(
            addr,
            &format!(
                "POST /api/images?author=alice HTTP/1.1\r\nHost: x\r\nContent-Length: {}\r\n\r\n",
                images::MAX_IMAGE_BYTES + 1
            ),
        );
        assert!(oversized.starts_with("HTTP/1.1 413"), "got: {oversized}");
        assert!(oversized.contains("10 MiB"), "got: {oversized}");
    }

    #[test]
    fn given_unsupported_image_type_when_uploading_then_400_and_nothing_stored() {
        let (addr, _state) = start_test_server();
        let response = upload_image(
            addr,
            "author=alice",
            b"<svg xmlns=\"http://www.w3.org/2000/svg\"></svg>",
        );
        let head = response_head(&response);
        assert!(head.starts_with("HTTP/1.1 400"), "got: {head}");
        let body = json_body(&response);
        assert!(
            body["error"]
                .as_str()
                .unwrap_or("")
                .contains("png, jpeg, gif, and webp"),
            "got: {body}"
        );
        let state = http(addr, "GET /api/state HTTP/1.1\r\nHost: x\r\n\r\n");
        let state =
            serde_json::from_str::<serde_json::Value>(state.split("\r\n\r\n").nth(1).unwrap_or(""))
                .unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(state["messages"].as_array().map(Vec::len), Some(0));
    }

    #[test]
    fn given_unknown_or_invalid_image_id_when_getting_then_404_or_400() {
        let (addr, _state) = start_test_server();
        let missing = http(addr, "GET /api/images/999 HTTP/1.1\r\nHost: x\r\n\r\n");
        assert!(missing.starts_with("HTTP/1.1 404"), "got: {missing}");
        let invalid = http(addr, "GET /api/images/abc HTTP/1.1\r\nHost: x\r\n\r\n");
        assert!(invalid.starts_with("HTTP/1.1 400"), "got: {invalid}");
    }

    #[test]
    fn given_image_without_caption_when_uploading_then_created_with_empty_text() {
        let (addr, _state) = start_test_server();
        let response = upload_image(addr, "author=alice", b"GIF89a");
        assert!(
            response.starts_with(b"HTTP/1.1 201"),
            "got: {}",
            response_head(&response)
        );
        let msg = json_body(&response);
        assert_eq!(msg["text"], "");
        assert_eq!(msg["image"]["media_type"], "image/gif");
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

    fn wait_for_state_text(addr: std::net::SocketAddr, needle: &str) {
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while !state_contains(addr, needle) {
            assert!(
                std::time::Instant::now() < deadline,
                "state did not contain {needle:?}"
            );
            std::thread::sleep(Duration::from_millis(20));
        }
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
        wait_for_state_text(addr, "watcher joined the party");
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
        wait_for_state_text(addr, "alice joined the party");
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
        wait_for_state_text(addr, "alice left the party");
        wait_for_state_text(addr, "bob joined the party");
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

    #[test]
    fn given_sse_client_when_file_is_uploaded_then_files_event_is_received() {
        let (addr, _state, _dir) = start_test_server_with_files();
        let reader = std::thread::spawn(move || {
            let mut s = TcpStream::connect(addr).unwrap_or_else(|e| panic!("{e}"));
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
                        if buf.contains("event: files") {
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
        wait_for_user(addr, "watcher");
        let response = upload(addr, "sse.txt", b"data");
        assert!(response.starts_with(b"HTTP/1.1 201"));
        let received = reader.join().unwrap_or_else(|e| panic!("{e:?}"));
        assert!(received.contains("event: files"), "got: {received}");
        assert!(received.contains("sse.txt"), "got: {received}");
    }
}

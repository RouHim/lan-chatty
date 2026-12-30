//! Minimal HTTP/1.1 server plumbing on std::net. One request per connection
//! (`Connection: close`), except the SSE stream which stays open.

use serde::Serialize;
use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::time::Duration;

const MAX_HEAD_BYTES: usize = 64 * 1024;
const MAX_BODY_BYTES: usize = 256 * 1024;
const READ_TIMEOUT_SECS: u64 = 30;

#[derive(Debug)]
pub struct Request {
    pub method: String,
    pub path: String,
    pub query: HashMap<String, String>,
    pub body: Vec<u8>,
}

pub struct Response {
    pub status: u16,
    pub content_type: &'static str,
    pub body: Vec<u8>,
}

impl Response {
    pub fn new(status: u16, content_type: &'static str, body: impl Into<Vec<u8>>) -> Response {
        Response {
            status,
            content_type,
            body: body.into(),
        }
    }

    pub fn json<T: Serialize>(status: u16, value: &T) -> Response {
        match serde_json::to_vec(value) {
            Ok(bytes) => Response::new(status, "application/json; charset=utf-8", bytes),
            // static body: cannot fail to serialize, no recursion into error_json
            Err(_) => Response::new(
                500,
                "application/json; charset=utf-8",
                b"{\"error\":\"serialization failed\"}".to_vec(),
            ),
        }
    }

    pub fn error_json(status: u16, message: &str) -> Response {
        Response::json(status, &serde_json::json!({ "error": message }))
    }

    pub fn bytes(&self) -> Vec<u8> {
        let reason = status_text(self.status);
        let head = format!(
            "HTTP/1.1 {status} {reason}\r\nContent-Type: {ctype}\r\nContent-Length: {len}\r\nConnection: close\r\n\r\n",
            status = self.status,
            ctype = self.content_type,
            len = self.body.len()
        );
        let mut out = head.into_bytes();
        out.extend_from_slice(&self.body);
        out
    }
}

pub fn status_text(status: u16) -> &'static str {
    match status {
        200 => "OK",
        201 => "Created",
        400 => "Bad Request",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        413 => "Payload Too Large",
        500 => "Internal Server Error",
        _ => "Unknown",
    }
}

pub fn url_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'%' if i + 2 < bytes.len() => {
                let hex = &input[i + 1..i + 3];
                match u8::from_str_radix(hex, 16) {
                    Ok(b) => {
                        out.push(b);
                        i += 3;
                    }
                    Err(_) => {
                        out.push(b'%');
                        i += 1;
                    }
                }
            }
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            b => {
                out.push(b);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn parse_query(query: &str) -> HashMap<String, String> {
    let mut out = HashMap::new();
    for pair in query.split('&') {
        if pair.is_empty() {
            continue;
        }
        let (k, v) = match pair.split_once('=') {
            Some((k, v)) => (k, v),
            None => (pair, ""),
        };
        out.insert(url_decode(k), url_decode(v));
    }
    out
}

/// Parse a raw request head (`METHOD SP TARGET SP HTTP/1.1\r\n...\r\n\r\n`) plus body.
pub fn parse_request(head: &[u8], body: &[u8]) -> Option<Request> {
    let text = std::str::from_utf8(head).ok()?;
    let mut lines = text.split("\r\n");
    let request_line = lines.next()?;
    let mut parts = request_line.split_whitespace();
    let method = parts.next()?.to_string();
    let target = parts.next()?.to_string();
    if !method.chars().all(|c| c.is_ascii_uppercase()) {
        return None;
    }
    let (path, query) = match target.split_once('?') {
        Some((p, q)) => (p.to_string(), parse_query(q)),
        None => (target.clone(), HashMap::new()),
    };
    if path.is_empty() || !path.starts_with('/') {
        return None;
    }
    Some(Request {
        method,
        path,
        query,
        body: body.to_vec(),
    })
}

/// Read one request from the stream. Returns None on EOF or malformed input.
pub fn read_request(stream: &mut TcpStream) -> std::io::Result<Option<Request>> {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(READ_TIMEOUT_SECS)));
    let mut buf: Vec<u8> = Vec::with_capacity(8192);
    let mut chunk = [0u8; 8192];
    let head_end;
    loop {
        if let Some(pos) = find_subsequence(&buf, b"\r\n\r\n") {
            head_end = pos;
            break;
        }
        if buf.len() > MAX_HEAD_BYTES {
            return Ok(None);
        }
        match stream.read(&mut chunk) {
            Ok(0) => return Ok(None),
            Ok(n) => buf.extend_from_slice(&chunk[..n]),
            Err(e) => return Err(e),
        }
    }
    let head = buf[..head_end].to_vec();
    let mut rest = buf[head_end + 4..].to_vec();
    let content_length = std::str::from_utf8(&head)
        .ok()
        .and_then(|h| {
            h.lines().skip(1).find_map(|l| {
                l.to_ascii_lowercase()
                    .strip_prefix("content-length:")
                    .map(|v| v.trim().to_string())
            })
        })
        .and_then(|v| v.parse::<usize>().ok())
        .unwrap_or(0);
    if content_length > MAX_BODY_BYTES {
        let _ = write_response(stream, &Response::error_json(413, "request body too large"));
        return Ok(None);
    }
    while rest.len() < content_length {
        match stream.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => rest.extend_from_slice(&chunk[..n]),
            Err(e) => return Err(e),
        }
    }
    Ok(parse_request(
        &head,
        &rest[..content_length.min(rest.len())],
    ))
}

pub fn write_response(stream: &mut TcpStream, response: &Response) -> std::io::Result<()> {
    stream.write_all(&response.bytes())?;
    stream.flush()
}

fn find_subsequence(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).position(|w| w == needle)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn given_simple_get_when_parsing_then_method_path_and_query_extracted() {
        let head = b"GET /api/events?session=abc&name=Al%20ice+42 HTTP/1.1\r\nHost: x\r\n\r\n";
        let req = parse_request(head, b"").unwrap_or_else(|| panic!("should parse"));
        assert_eq!(req.method, "GET");
        assert_eq!(req.path, "/api/events");
        assert_eq!(req.query.get("session").map(|s| s.as_str()), Some("abc"));
        assert_eq!(req.query.get("name").map(|s| s.as_str()), Some("Al ice 42"));
    }

    #[test]
    fn given_post_with_body_when_parsing_then_body_attached() {
        let head = b"POST /api/messages HTTP/1.1\r\nContent-Length: 5\r\n\r\n";
        let req = parse_request(head, b"hello").unwrap_or_else(|| panic!("should parse"));
        assert_eq!(req.method, "POST");
        assert_eq!(req.body, b"hello");
    }

    #[test]
    fn given_garbage_when_parsing_then_none() {
        assert!(parse_request(b"not http at all\r\n\r\n", b"").is_none());
        assert!(parse_request(b"get /x HTTP/1.1\r\n\r\n", b"").is_none()); // lowercase method rejected
        assert!(parse_request(b"GET x HTTP/1.1\r\n\r\n", b"").is_none()); // no leading slash
    }

    #[test]
    fn given_response_when_serializing_then_head_contains_status_and_length() {
        let r = Response::json(201, &serde_json::json!({"ok": true}));
        let bytes = r.bytes();
        let text = String::from_utf8_lossy(&bytes);
        assert!(text.starts_with("HTTP/1.1 201 Created\r\n"));
        assert!(text.contains("Content-Type: application/json; charset=utf-8\r\n"));
        assert!(text.contains("Connection: close\r\n"));
        assert!(text.ends_with("{\"ok\":true}"));
    }

    #[test]
    fn given_percent_encoding_when_decoding_then_utf8_and_plus_handled() {
        assert_eq!(url_decode("a%20b+c"), "a b c");
        assert_eq!(url_decode("%C3%A4"), "ä");
        assert_eq!(url_decode("%zz"), "%zz");
    }

    #[test]
    fn given_oversized_content_length_when_reading_request_then_413_and_none() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let mut client = TcpStream::connect(addr).unwrap();
        let (mut server, _) = listener.accept().unwrap();
        client
            .write_all(b"POST /api/messages HTTP/1.1\r\nContent-Length: 300000\r\n\r\n")
            .unwrap();
        let res = read_request(&mut server).unwrap();
        assert!(res.is_none(), "oversized body must be rejected");
        drop(server);
        let mut out = String::new();
        client.read_to_string(&mut out).unwrap();
        assert!(out.contains("HTTP/1.1 413"), "got: {out}");
    }

    #[test]
    fn given_head_over_64kib_without_terminator_when_reading_request_then_none() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let mut client = TcpStream::connect(addr).unwrap();
        let (mut server, _) = listener.accept().unwrap();
        // no \r\n\r\n, so the head never terminates; push past MAX_HEAD_BYTES
        client.write_all(&vec![b'a'; 70 * 1024]).unwrap();
        let res = read_request(&mut server).unwrap();
        assert!(res.is_none(), "oversized head must be rejected");
    }
}

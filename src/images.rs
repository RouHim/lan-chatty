//! Chat image use case: magic-byte sniffing, type/size checks, and persistence.

use crate::api::{ApiError, AppState};
use crate::db::MessageRow;
use crate::validate;
use std::path::Path;
use std::sync::Arc;

pub const MAX_IMAGE_BYTES: u64 = 10 * 1024 * 1024;
const MIN_FREE_BYTES: u64 = 1024 * 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ImageFormat {
    Png,
    Jpeg,
    Gif,
    Webp,
}

impl ImageFormat {
    pub fn media_type(self) -> &'static str {
        match self {
            ImageFormat::Png => "image/png",
            ImageFormat::Jpeg => "image/jpeg",
            ImageFormat::Gif => "image/gif",
            ImageFormat::Webp => "image/webp",
        }
    }

    pub fn extension(self) -> &'static str {
        match self {
            ImageFormat::Png => "png",
            ImageFormat::Jpeg => "jpg",
            ImageFormat::Gif => "gif",
            ImageFormat::Webp => "webp",
        }
    }

    pub fn from_media_type(media_type: &str) -> Option<ImageFormat> {
        match media_type {
            "image/png" => Some(ImageFormat::Png),
            "image/jpeg" => Some(ImageFormat::Jpeg),
            "image/gif" => Some(ImageFormat::Gif),
            "image/webp" => Some(ImageFormat::Webp),
            _ => None,
        }
    }
}

pub fn sniff_format(bytes: &[u8]) -> Option<ImageFormat> {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some(ImageFormat::Png)
    } else if bytes.starts_with(b"\xff\xd8\xff") {
        Some(ImageFormat::Jpeg)
    } else if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        Some(ImageFormat::Gif)
    } else if bytes.len() >= 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        Some(ImageFormat::Webp)
    } else {
        None
    }
}

fn check_space(available: u64, incoming: u64) -> Result<(), String> {
    let usable = available
        .checked_sub(MIN_FREE_BYTES)
        .ok_or_else(|| "less than 1 GiB of free space remains".to_string())?;
    if incoming > usable {
        return Err(format!(
            "image needs {incoming} bytes but only {usable} bytes are available below the 1 GiB reserve"
        ));
    }
    Ok(())
}

fn ensure_space(dir: &Path, incoming: u64) -> Result<(), ApiError> {
    let available = fs4::available_space(dir)
        .map_err(|e| ApiError::internal(format!("cannot check free space: {e}")))?;
    check_space(available, incoming).map_err(|message| ApiError {
        status: 507,
        message,
    })
}

pub fn post_image(
    state: &Arc<AppState>,
    author: &str,
    caption: &str,
    bytes: &[u8],
) -> Result<MessageRow, ApiError> {
    let author = validate::validate_name(author).map_err(ApiError::bad_request)?;
    let caption = if caption.trim().is_empty() {
        String::new()
    } else {
        validate::validate_message(caption).map_err(ApiError::bad_request)?
    };
    if bytes.len() as u64 > MAX_IMAGE_BYTES {
        return Err(ApiError {
            status: 413,
            message: "image must be at most 10 MiB".to_string(),
        });
    }
    let format = sniff_format(bytes)
        .ok_or_else(|| ApiError::bad_request("only png, jpeg, gif, and webp images are allowed"))?;
    if let Some(dir) = &state.image_storage_dir {
        ensure_space(dir, bytes.len() as u64)?;
    }
    let msg = state.with_db(|db| {
        db.insert_image_message(&author, &caption, format.media_type(), bytes)
            .map_err(ApiError::from)
    })?;
    state.hub.broadcast_json("message", &msg);
    Ok(msg)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::Db;

    #[test]
    fn given_supported_signatures_when_sniffing_then_format_is_identified() {
        assert_eq!(
            sniff_format(b"\x89PNG\r\n\x1a\nrest"),
            Some(ImageFormat::Png)
        );
        assert_eq!(sniff_format(b"\xff\xd8\xffrest"), Some(ImageFormat::Jpeg));
        assert_eq!(sniff_format(b"GIF87arest"), Some(ImageFormat::Gif));
        assert_eq!(sniff_format(b"GIF89arest"), Some(ImageFormat::Gif));
        assert_eq!(
            sniff_format(b"RIFF\x12\x00\x00\x00WEBPrest"),
            Some(ImageFormat::Webp)
        );
    }

    #[test]
    fn given_unsupported_or_truncated_bytes_when_sniffing_then_none() {
        assert_eq!(sniff_format(b""), None);
        assert_eq!(
            sniff_format(b"<svg xmlns=\"http://www.w3.org/2000/svg\"/>"),
            None
        );
        assert_eq!(sniff_format(b"RIFF\x12\x00\x00\x00WAVE"), None);
        assert_eq!(sniff_format(b"\x89PNG"), None);
        assert_eq!(sniff_format(b"GIF8"), None);
    }

    #[test]
    fn given_free_space_reserve_when_checking_then_only_space_above_cap_is_usable() {
        assert!(check_space(MIN_FREE_BYTES + 100, 100).is_ok());
        let over = check_space(MIN_FREE_BYTES + 100, 101).unwrap_err();
        assert!(over.contains("1 GiB reserve"), "got: {over}");
        let under = check_space(MIN_FREE_BYTES - 1, 1).unwrap_err();
        assert!(under.contains("1 GiB"), "got: {under}");
    }

    #[test]
    fn given_unsupported_bytes_when_posting_then_400_and_nothing_stored() {
        let state = Arc::new(AppState::new(
            Db::in_memory().unwrap_or_else(|e| panic!("{e}")),
        ));
        let err = post_image(&state, "alice", "caption", b"<svg></svg>").unwrap_err();
        assert_eq!(err.status, 400);
        assert!(
            state
                .with_db(|db| db.last_messages(10).map_err(ApiError::from))
                .unwrap_or_else(|e| panic!("{}", e.message))
                .is_empty()
        );
    }

    #[test]
    fn given_valid_png_when_posting_then_metadata_persisted_and_message_broadcast() {
        let state = Arc::new(AppState::new(
            Db::in_memory().unwrap_or_else(|e| panic!("{e}")),
        ));
        let (_id, rx) = state.hub.subscribe();
        let png = b"\x89PNG\r\n\x1a\nbody";
        let msg = post_image(&state, "alice", "  look at this  ", png)
            .unwrap_or_else(|e| panic!("{}", e.message));
        assert_eq!(msg.text, "look at this");
        assert_eq!(
            msg.image.as_ref().map(|i| i.media_type.as_str()),
            Some("image/png")
        );
        let frame = rx
            .recv_timeout(std::time::Duration::from_secs(1))
            .unwrap_or_else(|e| panic!("{e}"));
        assert!(frame.contains("event: message"), "got: {frame}");
        assert!(
            frame.contains("\"image\":{\"media_type\":\"image/png\""),
            "got: {frame}"
        );
    }

    #[test]
    fn given_blank_caption_when_posting_then_text_is_empty() {
        let state = Arc::new(AppState::new(
            Db::in_memory().unwrap_or_else(|e| panic!("{e}")),
        ));
        let msg = post_image(&state, "alice", "   ", b"GIF89a")
            .unwrap_or_else(|e| panic!("{}", e.message));
        assert_eq!(msg.text, "");
    }

    #[test]
    fn given_too_long_caption_or_invalid_author_when_posting_then_400() {
        let state = Arc::new(AppState::new(
            Db::in_memory().unwrap_or_else(|e| panic!("{e}")),
        ));
        let long = "x".repeat(validate::MAX_MESSAGE_LEN + 1);
        assert_eq!(
            post_image(&state, "alice", &long, b"GIF89a")
                .unwrap_err()
                .status,
            400
        );
        assert_eq!(
            post_image(&state, "  ", "hi", b"GIF89a")
                .unwrap_err()
                .status,
            400
        );
    }

    #[test]
    fn given_oversize_image_when_posting_then_413() {
        let state = Arc::new(AppState::new(
            Db::in_memory().unwrap_or_else(|e| panic!("{e}")),
        ));
        let bytes = vec![0u8; (MAX_IMAGE_BYTES + 1) as usize];
        let err = post_image(&state, "alice", "", &bytes).unwrap_err();
        assert_eq!(err.status, 413);
    }
}

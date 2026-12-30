//! Chat message use case: validate, persist, broadcast.

use crate::api::{ApiError, AppState};
use crate::db::MessageRow;
use crate::validate;
use std::sync::Arc;

pub fn post_message(
    state: &Arc<AppState>,
    author: &str,
    text: &str,
) -> Result<MessageRow, ApiError> {
    let author = validate::validate_name(author).map_err(ApiError::bad_request)?;
    let text = validate::validate_message(text).map_err(ApiError::bad_request)?;
    let msg = state.with_db(|db| db.insert_message(&author, &text).map_err(ApiError::from))?;
    state.hub.broadcast_json("message", &msg);
    Ok(msg)
}

/// System messages (join/leave) are built server-side from already-validated
/// names; they persist and broadcast like normal messages but skip user-input
/// validation.
pub fn post_system_message(state: &Arc<AppState>, text: &str) -> Result<MessageRow, ApiError> {
    let msg = state.with_db(|db| db.insert_system_message(text).map_err(ApiError::from))?;
    state.hub.broadcast_json("message", &msg);
    Ok(msg)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::Db;
    use std::time::Duration;

    #[test]
    fn given_invalid_author_when_posting_message_then_400_and_no_broadcast() {
        let state = Arc::new(AppState::new(Db::in_memory().unwrap()));
        let (_id, rx) = state.hub.subscribe();
        let err = post_message(&state, "   ", "hello").unwrap_err();
        assert_eq!(err.status, 400);
        assert!(rx.recv_timeout(Duration::from_millis(200)).is_err());
    }

    #[test]
    fn given_valid_message_when_posting_then_broadcasts_message_event() {
        let state = Arc::new(AppState::new(Db::in_memory().unwrap()));
        let (_id, rx) = state.hub.subscribe();
        let msg = post_message(&state, "alice", "hi").unwrap_or_else(|e| panic!("{}", e.message));
        assert_eq!(msg.text, "hi");
        let frame = rx.recv_timeout(Duration::from_secs(1)).unwrap();
        assert!(frame.contains("event: message"), "got: {frame}");
    }
}

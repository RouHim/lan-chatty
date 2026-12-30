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

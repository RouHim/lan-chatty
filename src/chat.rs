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
    let msg = {
        let db = state
            .db
            .lock()
            .map_err(|_| ApiError::internal("db lock poisoned"))?;
        db.insert_message(&author, &text).map_err(ApiError::from)?
    };
    match serde_json::to_string(&msg) {
        Ok(data) => state.hub.broadcast("message", &data),
        Err(e) => tracing::error!(error = %e, "failed to serialize message"),
    }
    Ok(msg)
}

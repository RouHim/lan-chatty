//! Poll use cases: create, vote (one changeable vote per username), close, delete.

use crate::api::{ApiError, AppState};
use crate::db::{PollRow, StoreError};
use crate::validate;
use std::sync::Arc;

fn broadcast_poll(state: &Arc<AppState>, poll: &PollRow) {
    match serde_json::to_string(poll) {
        Ok(data) => state.hub.broadcast("poll", &data),
        Err(e) => tracing::error!(error = %e, "failed to serialize poll"),
    }
}

pub fn create_poll(
    state: &Arc<AppState>,
    author: &str,
    title: &str,
    options: &[String],
) -> Result<PollRow, ApiError> {
    let author = validate::validate_name(author).map_err(ApiError::bad_request)?;
    let title = validate::validate_title(title).map_err(ApiError::bad_request)?;
    let options = validate::validate_options(options).map_err(ApiError::bad_request)?;
    let poll = {
        let db = state
            .db
            .lock()
            .map_err(|_| ApiError::internal("db lock poisoned"))?;
        db.create_poll(&author, &title, &options)
            .map_err(ApiError::from)?
    };
    broadcast_poll(state, &poll);
    Ok(poll)
}

pub fn vote_on_poll(
    state: &Arc<AppState>,
    poll_id: i64,
    author: &str,
    option_index: i64,
) -> Result<PollRow, ApiError> {
    let author = validate::validate_name(author).map_err(ApiError::bad_request)?;
    let poll = {
        let db = state
            .db
            .lock()
            .map_err(|_| ApiError::internal("db lock poisoned"))?;
        db.vote(poll_id, &author, option_index)
            .map_err(ApiError::from)?
    };
    broadcast_poll(state, &poll);
    Ok(poll)
}

pub fn close_poll(state: &Arc<AppState>, poll_id: i64, author: &str) -> Result<PollRow, ApiError> {
    let author = validate::validate_name(author).map_err(ApiError::bad_request)?;
    let poll = {
        let db = state
            .db
            .lock()
            .map_err(|_| ApiError::internal("db lock poisoned"))?;
        let owner = db.poll_author(poll_id).map_err(ApiError::from)?;
        if owner != author {
            return Err(ApiError::forbidden("only the poll creator can close it"));
        }
        db.set_closed(poll_id, true).map_err(ApiError::from)?
    };
    broadcast_poll(state, &poll);
    Ok(poll)
}

pub fn delete_poll(state: &Arc<AppState>, poll_id: i64, author: &str) -> Result<(), ApiError> {
    let author = validate::validate_name(author).map_err(ApiError::bad_request)?;
    {
        let db = state
            .db
            .lock()
            .map_err(|_| ApiError::internal("db lock poisoned"))?;
        let owner = db.poll_author(poll_id).map_err(ApiError::from)?;
        if owner != author {
            return Err(ApiError::forbidden("only the poll creator can delete it"));
        }
        db.delete_poll(poll_id).map_err(ApiError::from)?
    }
    match serde_json::to_string(&serde_json::json!({ "id": poll_id })) {
        Ok(data) => state.hub.broadcast("poll_deleted", &data),
        Err(e) => tracing::error!(error = %e, "failed to serialize poll deletion"),
    }
    Ok(())
}

pub fn list_polls(state: &Arc<AppState>) -> Result<Vec<PollRow>, ApiError> {
    let db = state
        .db
        .lock()
        .map_err(|_| ApiError::internal("db lock poisoned"))?;
    db.list_polls().map_err(ApiError::from)
}

impl From<StoreError> for ApiError {
    fn from(e: StoreError) -> ApiError {
        match e {
            StoreError::PollNotFound => ApiError::not_found("poll not found"),
            StoreError::PollClosed => ApiError::forbidden("poll is closed"),
            StoreError::OptionOutOfRange => ApiError::bad_request("option index out of range"),
            StoreError::Sql(err) => ApiError::internal(format!("database error: {err}")),
        }
    }
}

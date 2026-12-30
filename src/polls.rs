//! Poll use cases: create (single- or multi-vote), vote, append an option, close, delete.

use crate::api::{ApiError, AppState};
use crate::db::PollRow;
use crate::validate;
use std::sync::Arc;

pub fn create_poll(
    state: &Arc<AppState>,
    author: &str,
    title: &str,
    options: &[String],
    multi: bool,
) -> Result<PollRow, ApiError> {
    let author = validate::validate_name(author).map_err(ApiError::bad_request)?;
    let title = validate::validate_title(title).map_err(ApiError::bad_request)?;
    let options = validate::validate_options(options).map_err(ApiError::bad_request)?;
    let poll = state.with_db(|db| {
        db.create_poll(&author, &title, &options, multi)
            .map_err(ApiError::from)
    })?;
    state.hub.broadcast_json("poll", &poll);
    Ok(poll)
}

/// Anyone may append a free-text option to an open poll (ordering use case).
pub fn add_option(state: &Arc<AppState>, poll_id: i64, option: &str) -> Result<PollRow, ApiError> {
    let option = validate::validate_option(option).map_err(ApiError::bad_request)?;
    let poll = state.with_db(|db| db.add_option(poll_id, &option).map_err(ApiError::from))?;
    state.hub.broadcast_json("poll", &poll);
    Ok(poll)
}

pub fn vote_on_poll(
    state: &Arc<AppState>,
    poll_id: i64,
    author: &str,
    option_index: i64,
) -> Result<PollRow, ApiError> {
    let author = validate::validate_name(author).map_err(ApiError::bad_request)?;
    let poll = state.with_db(|db| {
        db.vote(poll_id, &author, option_index)
            .map_err(ApiError::from)
    })?;
    state.hub.broadcast_json("poll", &poll);
    Ok(poll)
}

pub fn close_poll(state: &Arc<AppState>, poll_id: i64, author: &str) -> Result<PollRow, ApiError> {
    let author = validate::validate_name(author).map_err(ApiError::bad_request)?;
    let poll = state.with_db(|db| {
        let owner = db.poll_author(poll_id).map_err(ApiError::from)?;
        if owner != author {
            return Err(ApiError::forbidden("only the poll creator can close it"));
        }
        db.set_closed(poll_id, true).map_err(ApiError::from)
    })?;
    state.hub.broadcast_json("poll", &poll);
    Ok(poll)
}

pub fn delete_poll(state: &Arc<AppState>, poll_id: i64, author: &str) -> Result<(), ApiError> {
    let author = validate::validate_name(author).map_err(ApiError::bad_request)?;
    state.with_db(|db| {
        let owner = db.poll_author(poll_id).map_err(ApiError::from)?;
        if owner != author {
            return Err(ApiError::forbidden("only the poll creator can delete it"));
        }
        db.delete_poll(poll_id).map_err(ApiError::from)
    })?;
    state
        .hub
        .broadcast_json("poll_deleted", &serde_json::json!({ "id": poll_id }));
    Ok(())
}

pub fn list_polls(state: &Arc<AppState>) -> Result<Vec<PollRow>, ApiError> {
    state.with_db(|db| db.list_polls().map_err(ApiError::from))
}

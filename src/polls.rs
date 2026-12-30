//! Poll use cases: create (single- or multi-vote), vote, append an option, close, delete.

use crate::api::{ApiError, AppState};
use crate::db::{Db, PollRow};
use crate::validate;
use std::sync::Arc;

fn require_owner(db: &Db, poll_id: i64, author: &str, action: &str) -> Result<(), ApiError> {
    let owner = db.poll_author(poll_id).map_err(ApiError::from)?;
    if owner != author {
        return Err(ApiError::forbidden(format!(
            "only the poll creator can {action}"
        )));
    }
    Ok(())
}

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
        require_owner(db, poll_id, &author, "close it")?;
        db.set_closed(poll_id, true).map_err(ApiError::from)
    })?;
    state.hub.broadcast_json("poll", &poll);
    Ok(poll)
}

pub fn delete_poll(state: &Arc<AppState>, poll_id: i64, author: &str) -> Result<(), ApiError> {
    let author = validate::validate_name(author).map_err(ApiError::bad_request)?;
    state.with_db(|db| {
        require_owner(db, poll_id, &author, "delete it")?;
        db.delete_poll(poll_id).map_err(ApiError::from)
    })?;
    state
        .hub
        .broadcast_json("poll_deleted", &serde_json::json!({ "id": poll_id }));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::Db;
    use std::time::Duration;

    fn state() -> Arc<AppState> {
        Arc::new(AppState::new(Db::in_memory().unwrap()))
    }

    fn make_poll(state: &Arc<AppState>) -> PollRow {
        create_poll(
            state,
            "alice",
            "t",
            &["a".to_string(), "b".to_string()],
            false,
        )
        .unwrap_or_else(|e| panic!("{}", e.message))
    }

    #[test]
    fn given_non_creator_when_closing_then_403_and_no_broadcast() {
        let state = state();
        let poll = make_poll(&state);
        let (_id, rx) = state.hub.subscribe();
        let err = close_poll(&state, poll.id, "bob").unwrap_err();
        assert_eq!(err.status, 403);
        assert!(rx.recv_timeout(Duration::from_millis(200)).is_err());
    }

    #[test]
    fn given_non_creator_when_deleting_then_403_and_no_broadcast() {
        let state = state();
        let poll = make_poll(&state);
        let (_id, rx) = state.hub.subscribe();
        let err = delete_poll(&state, poll.id, "bob").unwrap_err();
        assert_eq!(err.status, 403);
        assert!(rx.recv_timeout(Duration::from_millis(200)).is_err());
    }

    #[test]
    fn given_creator_when_closing_then_broadcasts_poll_event() {
        let state = state();
        let poll = make_poll(&state);
        let (_id, rx) = state.hub.subscribe();
        close_poll(&state, poll.id, "alice").unwrap_or_else(|e| panic!("{}", e.message));
        let frame = rx.recv_timeout(Duration::from_secs(1)).unwrap();
        assert!(frame.contains("event: poll"), "got: {frame}");
    }
}

//! SQLite persistence. The whole chat history lives in one file inside the
//! container; when the container is removed, the chat is gone by design.

use rusqlite::{Connection, OptionalExtension, params};
use serde::Serialize;
use std::collections::HashMap;
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Debug)]
pub enum StoreError {
    Sql(rusqlite::Error),
    Serialize(serde_json::Error),
    PollNotFound,
    PollClosed,
    OptionOutOfRange,
    TooManyOptions,
}

impl From<rusqlite::Error> for StoreError {
    fn from(e: rusqlite::Error) -> Self {
        StoreError::Sql(e)
    }
}

impl From<serde_json::Error> for StoreError {
    fn from(e: serde_json::Error) -> Self {
        StoreError::Serialize(e)
    }
}

impl std::fmt::Display for StoreError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            StoreError::Sql(e) => write!(f, "database error: {e}"),
            StoreError::Serialize(e) => write!(f, "stored JSON is corrupt: {e}"),
            StoreError::PollNotFound => write!(f, "poll not found"),
            StoreError::PollClosed => write!(f, "poll is closed"),
            StoreError::OptionOutOfRange => write!(f, "option index out of range"),
            StoreError::TooManyOptions => write!(f, "poll has too many options"),
        }
    }
}

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct ImageInfo {
    pub media_type: String,
    pub size: u64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct StoredImage {
    pub media_type: String,
    pub bytes: Vec<u8>,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct MessageRow {
    pub id: i64,
    pub author: String,
    pub text: String,
    pub ts: i64,
    pub kind: String, // "chat" | "system"
    #[serde(skip_serializing_if = "Option::is_none")]
    pub image: Option<ImageInfo>,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct VoteRow {
    pub author: String,
    pub option_index: i64,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct PollRow {
    pub id: i64,
    pub author: String,
    pub title: String,
    pub options: Vec<String>,
    pub closed: bool,
    pub multi: bool,
    pub ts: i64,
    pub votes: Vec<VoteRow>,
}

fn now_ts() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

fn message_row(
    id: i64,
    author: &str,
    text: &str,
    ts: i64,
    kind: &str,
    image: Option<ImageInfo>,
) -> MessageRow {
    MessageRow {
        id,
        author: author.to_string(),
        text: text.to_string(),
        ts,
        kind: kind.to_string(),
        image,
    }
}

pub struct Db {
    conn: Connection,
}

const SCHEMA_VERSION: i64 = 3;

const SCHEMA: &str = "
    CREATE TABLE IF NOT EXISTS messages (
        id INTEGER PRIMARY KEY AUTOINCREMENT,
        author TEXT NOT NULL,
        text TEXT NOT NULL,
        ts INTEGER NOT NULL,
        kind TEXT NOT NULL DEFAULT 'chat'
    );
    CREATE TABLE IF NOT EXISTS images (
        message_id INTEGER PRIMARY KEY REFERENCES messages(id) ON DELETE CASCADE,
        media_type TEXT NOT NULL,
        bytes BLOB NOT NULL
    );
    CREATE TABLE IF NOT EXISTS polls (
        id INTEGER PRIMARY KEY AUTOINCREMENT,
        author TEXT NOT NULL,
        title TEXT NOT NULL,
        options TEXT NOT NULL,
        closed INTEGER NOT NULL DEFAULT 0,
        ts INTEGER NOT NULL,
        multi INTEGER NOT NULL DEFAULT 0
    );
    CREATE TABLE IF NOT EXISTS votes (
        poll_id INTEGER NOT NULL REFERENCES polls(id) ON DELETE CASCADE,
        author TEXT NOT NULL,
        option_index INTEGER NOT NULL,
        PRIMARY KEY (poll_id, author, option_index)
    );
    PRAGMA foreign_keys = ON;
";

fn init_schema(conn: &Connection) -> Result<(), StoreError> {
    let version: i64 = conn.pragma_query_value(None, "user_version", |r| r.get(0))?;
    let has_messages: Option<String> = conn
        .query_row(
            "SELECT name FROM sqlite_master WHERE type = 'table' AND name = 'messages'",
            [],
            |r| r.get(0),
        )
        .optional()?;
    if has_messages.is_some() && version < 2 {
        migrate_v1(conn)?;
    }
    conn.execute_batch(SCHEMA)?;
    conn.pragma_update(None, "user_version", SCHEMA_VERSION)?;
    Ok(())
}

/// v1 -> v2: `messages.kind` and `polls.multi` are additive columns; the votes
/// primary key grows to (poll_id, author, option_index) so multi-vote polls can
/// hold several options per author. Existing single votes copy over 1:1.
/// v2 -> v3 only adds the `images` table, which the base schema creates on open.
fn migrate_v1(conn: &Connection) -> Result<(), StoreError> {
    add_column_if_missing(conn, "messages", "kind", "TEXT NOT NULL DEFAULT 'chat'")?;
    add_column_if_missing(conn, "polls", "multi", "INTEGER NOT NULL DEFAULT 0")?;
    let mut stmt = conn.prepare("PRAGMA table_info(votes)")?;
    let rows = stmt.query_map([], |r| r.get::<_, i64>(5))?;
    let pk_width = rows
        .collect::<Result<Vec<i64>, _>>()?
        .into_iter()
        .filter(|pk| *pk > 0)
        .count() as i64;
    if pk_width == 2 {
        conn.execute_batch(
            "CREATE TABLE votes_v2 (
                poll_id INTEGER NOT NULL REFERENCES polls(id) ON DELETE CASCADE,
                author TEXT NOT NULL,
                option_index INTEGER NOT NULL,
                PRIMARY KEY (poll_id, author, option_index)
            );
            INSERT INTO votes_v2 (poll_id, author, option_index)
                SELECT poll_id, author, option_index FROM votes;
            DROP TABLE votes;
            ALTER TABLE votes_v2 RENAME TO votes;",
        )?;
    }
    Ok(())
}

// table/column names are hardcoded call-site constants, not user input
fn add_column_if_missing(
    conn: &Connection,
    table: &str,
    column: &str,
    decl: &str,
) -> Result<(), StoreError> {
    let mut stmt = conn.prepare(&format!("PRAGMA table_info({table})"))?;
    let rows = stmt.query_map([], |r| r.get::<_, String>(1))?;
    let exists = rows
        .collect::<Result<Vec<String>, _>>()?
        .iter()
        .any(|c| c == column);
    if !exists {
        conn.execute(
            &format!("ALTER TABLE {table} ADD COLUMN {column} {decl}"),
            [],
        )?;
    }
    Ok(())
}

fn map_poll_row(r: &rusqlite::Row) -> rusqlite::Result<PollRow> {
    let options_json: String = r.get(3)?;
    let options: Vec<String> = serde_json::from_str(&options_json)
        .map_err(|e| rusqlite::Error::ToSqlConversionFailure(Box::new(e)))?;
    Ok(PollRow {
        id: r.get(0)?,
        author: r.get(1)?,
        title: r.get(2)?,
        options,
        closed: r.get::<_, i64>(4)? != 0,
        ts: r.get(5)?,
        multi: r.get::<_, i64>(6)? != 0,
        votes: vec![],
    })
}

impl Db {
    pub fn open(path: &str) -> Result<Db, StoreError> {
        let conn = Connection::open(path)?;
        init_schema(&conn)?;
        Ok(Db { conn })
    }

    #[cfg(test)]
    pub fn in_memory() -> Result<Db, StoreError> {
        let conn = Connection::open_in_memory()?;
        init_schema(&conn)?;
        Ok(Db { conn })
    }

    pub fn insert_message(&self, author: &str, text: &str) -> Result<MessageRow, StoreError> {
        self.insert(author, text, "chat")
    }

    pub fn insert_system_message(&self, text: &str) -> Result<MessageRow, StoreError> {
        self.insert("", text, "system")
    }

    fn insert(&self, author: &str, text: &str, kind: &str) -> Result<MessageRow, StoreError> {
        let ts = now_ts();
        self.conn.execute(
            "INSERT INTO messages (author, text, ts, kind) VALUES (?1, ?2, ?3, ?4)",
            params![author, text, ts, kind],
        )?;
        let id = self.conn.last_insert_rowid();
        Ok(message_row(id, author, text, ts, kind, None))
    }

    pub fn insert_image_message(
        &self,
        author: &str,
        text: &str,
        media_type: &str,
        bytes: &[u8],
    ) -> Result<MessageRow, StoreError> {
        let ts = now_ts();
        let tx = self.conn.unchecked_transaction()?;
        tx.execute(
            "INSERT INTO messages (author, text, ts, kind) VALUES (?1, ?2, ?3, 'chat')",
            params![author, text, ts],
        )?;
        let id = tx.last_insert_rowid();
        tx.execute(
            "INSERT INTO images (message_id, media_type, bytes) VALUES (?1, ?2, ?3)",
            params![id, media_type, bytes],
        )?;
        tx.commit()?;
        Ok(message_row(
            id,
            author,
            text,
            ts,
            "chat",
            Some(ImageInfo {
                media_type: media_type.to_string(),
                size: bytes.len() as u64,
            }),
        ))
    }

    pub fn image(&self, message_id: i64) -> Result<Option<StoredImage>, StoreError> {
        let mut stmt = self
            .conn
            .prepare("SELECT media_type, bytes FROM images WHERE message_id = ?1")?;
        let image = stmt
            .query_row(params![message_id], |r| {
                Ok(StoredImage {
                    media_type: r.get(0)?,
                    bytes: r.get(1)?,
                })
            })
            .optional()?;
        Ok(image)
    }

    pub fn last_messages(&self, limit: i64) -> Result<Vec<MessageRow>, StoreError> {
        let mut stmt = self.conn.prepare(
            "SELECT m.id, m.author, m.text, m.ts, m.kind, i.media_type, length(i.bytes)
             FROM messages m LEFT JOIN images i ON i.message_id = m.id
             ORDER BY m.id DESC LIMIT ?1",
        )?;
        let rows = stmt.query_map(params![limit], |r| {
            let media_type: Option<String> = r.get(5)?;
            let size: Option<i64> = r.get(6)?;
            let image = media_type.map(|media_type| ImageInfo {
                media_type,
                size: size.unwrap_or(0) as u64,
            });
            Ok(MessageRow {
                id: r.get(0)?,
                author: r.get(1)?,
                text: r.get(2)?,
                ts: r.get(3)?,
                kind: r.get(4)?,
                image,
            })
        })?;
        let mut out: Vec<MessageRow> = rows.collect::<Result<_, _>>()?;
        out.reverse();
        Ok(out)
    }

    pub fn create_poll(
        &self,
        author: &str,
        title: &str,
        options: &[String],
        multi: bool,
    ) -> Result<PollRow, StoreError> {
        let options_json = serde_json::to_string(options)?;
        let ts = now_ts();
        self.conn.execute(
            "INSERT INTO polls (author, title, options, closed, ts, multi) VALUES (?1, ?2, ?3, 0, ?4, ?5)",
            params![author, title, options_json, ts, if multi { 1 } else { 0 }],
        )?;
        let id = self.conn.last_insert_rowid();
        Ok(PollRow {
            id,
            author: author.to_string(),
            title: title.to_string(),
            options: options.to_vec(),
            closed: false,
            multi,
            ts,
            votes: vec![],
        })
    }

    fn poll_row(&self, id: i64) -> Result<PollRow, StoreError> {
        let mut stmt = self.conn.prepare(
            "SELECT id, author, title, options, closed, ts, multi FROM polls WHERE id = ?1",
        )?;
        let mut row = stmt.query_map(params![id], map_poll_row)?;
        match row.next() {
            Some(r) => Ok(r?),
            None => Err(StoreError::PollNotFound),
        }
    }

    fn attach_votes(&self, poll: &mut PollRow) -> Result<(), StoreError> {
        let mut stmt = self
            .conn
            .prepare("SELECT author, option_index FROM votes WHERE poll_id = ?1 ORDER BY author, option_index")?;
        let rows = stmt.query_map(params![poll.id], |r| {
            Ok(VoteRow {
                author: r.get(0)?,
                option_index: r.get(1)?,
            })
        })?;
        poll.votes = rows.collect::<Result<_, _>>()?;
        Ok(())
    }

    pub fn get_poll(&self, id: i64) -> Result<PollRow, StoreError> {
        let mut poll = self.poll_row(id)?;
        self.attach_votes(&mut poll)?;
        Ok(poll)
    }

    pub fn list_polls(&self) -> Result<Vec<PollRow>, StoreError> {
        let mut stmt = self.conn.prepare(
            "SELECT id, author, title, options, closed, ts, multi FROM polls ORDER BY id",
        )?;
        let mut out: Vec<PollRow> = stmt
            .query_map(params![], map_poll_row)?
            .collect::<Result<_, _>>()?;
        drop(stmt);
        // one grouped query for every poll's votes instead of one SELECT per poll
        let mut vstmt = self.conn.prepare(
            "SELECT poll_id, author, option_index FROM votes ORDER BY poll_id, author, option_index",
        )?;
        let mut votes_by_poll: HashMap<i64, Vec<VoteRow>> = HashMap::new();
        let vrows = vstmt.query_map(params![], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                VoteRow {
                    author: r.get(1)?,
                    option_index: r.get(2)?,
                },
            ))
        })?;
        for r in vrows {
            let (poll_id, vote) = r?;
            votes_by_poll.entry(poll_id).or_default().push(vote);
        }
        for poll in out.iter_mut() {
            poll.votes = votes_by_poll.remove(&poll.id).unwrap_or_default();
        }
        Ok(out)
    }

    pub fn vote(
        &self,
        poll_id: i64,
        author: &str,
        option_index: i64,
    ) -> Result<PollRow, StoreError> {
        let mut poll = self.poll_row(poll_id)?;
        if poll.closed {
            return Err(StoreError::PollClosed);
        }
        if option_index < 0 || option_index as usize >= poll.options.len() {
            return Err(StoreError::OptionOutOfRange);
        }
        if poll.multi {
            // toggle: voting an already-voted option withdraws that vote
            let removed = self.conn.execute(
                "DELETE FROM votes WHERE poll_id = ?1 AND author = ?2 AND option_index = ?3",
                params![poll_id, author, option_index],
            )?;
            if removed == 0 {
                self.insert_vote(poll_id, author, option_index)?;
            }
        } else {
            // single-vote: replace any previous vote of this author
            self.conn.execute(
                "DELETE FROM votes WHERE poll_id = ?1 AND author = ?2",
                params![poll_id, author],
            )?;
            self.insert_vote(poll_id, author, option_index)?;
        }
        self.attach_votes(&mut poll)?;
        Ok(poll)
    }

    fn insert_vote(&self, poll_id: i64, author: &str, option_index: i64) -> Result<(), StoreError> {
        self.conn.execute(
            "INSERT INTO votes (poll_id, author, option_index) VALUES (?1, ?2, ?3)",
            params![poll_id, author, option_index],
        )?;
        Ok(())
    }

    pub fn add_option(&self, poll_id: i64, label: &str) -> Result<PollRow, StoreError> {
        let mut poll = self.poll_row(poll_id)?;
        if poll.closed {
            return Err(StoreError::PollClosed);
        }
        if poll.options.len() >= crate::validate::MAX_TOTAL_OPTIONS {
            return Err(StoreError::TooManyOptions);
        }
        poll.options.push(label.to_string());
        let options_json = serde_json::to_string(&poll.options)?;
        self.conn.execute(
            "UPDATE polls SET options = ?1 WHERE id = ?2",
            params![options_json, poll_id],
        )?;
        self.attach_votes(&mut poll)?;
        Ok(poll)
    }

    pub fn set_closed(&self, poll_id: i64, closed: bool) -> Result<PollRow, StoreError> {
        let mut poll = self.poll_row(poll_id)?; // existence check, returns PollNotFound otherwise
        self.conn.execute(
            "UPDATE polls SET closed = ?1 WHERE id = ?2",
            params![if closed { 1 } else { 0 }, poll_id],
        )?;
        poll.closed = closed;
        self.attach_votes(&mut poll)?;
        Ok(poll)
    }

    pub fn delete_poll(&self, poll_id: i64) -> Result<(), StoreError> {
        let n = self
            .conn
            .execute("DELETE FROM polls WHERE id = ?1", params![poll_id])?;
        if n == 0 {
            return Err(StoreError::PollNotFound);
        }
        Ok(())
    }

    pub fn poll_author(&self, poll_id: i64) -> Result<String, StoreError> {
        let mut stmt = self
            .conn
            .prepare("SELECT author FROM polls WHERE id = ?1")?;
        let mut rows = stmt.query_map(params![poll_id], |r| r.get::<_, String>(0))?;
        match rows.next() {
            Some(r) => Ok(r?),
            None => Err(StoreError::PollNotFound),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mem() -> Db {
        Db::in_memory().unwrap_or_else(|e| panic!("in-memory db should open: {e}"))
    }

    struct TempDbGuard(std::path::PathBuf);
    impl Drop for TempDbGuard {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.0);
        }
    }

    #[test]
    fn given_fresh_db_when_inserting_message_then_it_is_returned_with_id_and_ts() {
        let db = mem();
        let m = db
            .insert_message("alice", "hello")
            .unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(m.author, "alice");
        assert_eq!(m.text, "hello");
        assert!(m.id > 0);
        assert!(m.ts > 0);
    }

    #[test]
    fn given_three_messages_when_asking_last_two_then_newest_two_in_order() {
        let db = mem();
        db.insert_message("a", "one")
            .unwrap_or_else(|e| panic!("{e}"));
        db.insert_message("a", "two")
            .unwrap_or_else(|e| panic!("{e}"));
        db.insert_message("a", "three")
            .unwrap_or_else(|e| panic!("{e}"));
        let msgs = db.last_messages(2).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(msgs.len(), 2);
        assert_eq!(msgs[0].text, "two");
        assert_eq!(msgs[1].text, "three");
    }

    #[test]
    fn given_two_users_when_both_vote_then_both_votes_present() {
        let db = mem();
        let p = db
            .create_poll("bob", "game?", &["a".to_string(), "b".to_string()], false)
            .unwrap_or_else(|e| panic!("{e}"));
        db.vote(p.id, "alice", 0).unwrap_or_else(|e| panic!("{e}"));
        let p = db.vote(p.id, "carol", 1).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(p.votes.len(), 2);
    }

    #[test]
    fn given_closed_poll_when_voting_then_poll_closed_error() {
        let db = mem();
        let p = db
            .create_poll("bob", "t", &["a".to_string(), "b".to_string()], false)
            .unwrap_or_else(|e| panic!("{e}"));
        db.set_closed(p.id, true).unwrap_or_else(|e| panic!("{e}"));
        let err = db.vote(p.id, "alice", 0).unwrap_err();
        assert!(matches!(err, StoreError::PollClosed));
    }

    #[test]
    fn given_poll_with_two_options_when_voting_index_5_then_out_of_range_error() {
        let db = mem();
        let p = db
            .create_poll("bob", "t", &["a".to_string(), "b".to_string()], false)
            .unwrap_or_else(|e| panic!("{e}"));
        let err = db.vote(p.id, "alice", 5).unwrap_err();
        assert!(matches!(err, StoreError::OptionOutOfRange));
    }

    #[test]
    fn given_unknown_poll_when_voting_then_not_found_error() {
        let db = mem();
        let err = db.vote(999, "alice", 0).unwrap_err();
        assert!(matches!(err, StoreError::PollNotFound));
    }

    #[test]
    fn given_poll_when_deleted_then_votes_and_poll_are_gone() {
        let db = mem();
        let p = db
            .create_poll("bob", "t", &["a".to_string(), "b".to_string()], false)
            .unwrap_or_else(|e| panic!("{e}"));
        db.vote(p.id, "alice", 0).unwrap_or_else(|e| panic!("{e}"));
        db.delete_poll(p.id).unwrap_or_else(|e| panic!("{e}"));
        assert!(matches!(db.get_poll(p.id), Err(StoreError::PollNotFound)));
    }

    #[test]
    fn given_unknown_poll_when_deleting_then_not_found_error() {
        let db = mem();
        assert!(matches!(db.delete_poll(42), Err(StoreError::PollNotFound)));
    }

    #[test]
    fn given_poll_when_listing_then_votes_attached_and_closed_flag_set() {
        let db = mem();
        let p = db
            .create_poll("bob", "t", &["a".to_string(), "b".to_string()], false)
            .unwrap_or_else(|e| panic!("{e}"));
        db.vote(p.id, "alice", 1).unwrap_or_else(|e| panic!("{e}"));
        db.set_closed(p.id, true).unwrap_or_else(|e| panic!("{e}"));
        let polls = db.list_polls().unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(polls.len(), 1);
        assert!(polls[0].closed);
        assert_eq!(polls[0].votes.len(), 1);
        assert_eq!(polls[0].options, vec!["a".to_string(), "b".to_string()]);
    }

    #[test]
    fn given_chat_message_when_inserted_then_kind_is_chat() {
        let db = mem();
        let m = db
            .insert_message("alice", "hi")
            .unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(m.kind, "chat");
        assert_eq!(m.image, None);
    }

    #[test]
    fn given_image_message_when_inserted_then_history_has_metadata_and_bytes_round_trip() {
        let db = mem();
        let bytes = b"\x89PNG\r\n\x1a\nfake-png-body";
        let m = db
            .insert_image_message("alice", "party pic", "image/png", bytes)
            .unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(m.text, "party pic");
        assert_eq!(
            m.image,
            Some(ImageInfo {
                media_type: "image/png".to_string(),
                size: bytes.len() as u64,
            })
        );

        let msgs = db.last_messages(10).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(msgs.len(), 1);
        assert_eq!(msgs[0].image, m.image);

        let stored = db
            .image(m.id)
            .unwrap_or_else(|e| panic!("{e}"))
            .unwrap_or_else(|| panic!("image should exist"));
        assert_eq!(stored.media_type, "image/png");
        assert_eq!(stored.bytes, bytes);
        assert!(
            db.image(m.id + 999)
                .unwrap_or_else(|e| panic!("{e}"))
                .is_none()
        );
    }

    #[test]
    fn given_system_message_when_inserted_then_kind_system_and_listed_in_history() {
        // no image metadata on text-only or system rows
        let db = mem();
        db.insert_message("alice", "hi")
            .unwrap_or_else(|e| panic!("{e}"));
        let m = db
            .insert_system_message("bob joined the party")
            .unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(m.kind, "system");
        let msgs = db.last_messages(10).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(msgs.len(), 2);
        assert_eq!(msgs[1].kind, "system");
        assert_eq!(msgs[1].text, "bob joined the party");
        assert_eq!(msgs[1].image, None);
    }

    #[test]
    fn given_image_message_with_empty_caption_when_inserted_then_text_is_empty() {
        let db = mem();
        let m = db
            .insert_image_message("alice", "", "image/webp", b"RIFF\x00\x00\x00\x00WEBP")
            .unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(m.text, "");
        assert_eq!(m.kind, "chat");
    }

    #[test]
    fn given_multi_poll_when_voting_same_option_twice_then_vote_toggles_off() {
        let db = mem();
        let p = db
            .create_poll("bob", "pizza", &["a".to_string(), "b".to_string()], true)
            .unwrap_or_else(|e| panic!("{e}"));
        assert!(p.multi);
        db.vote(p.id, "alice", 0).unwrap_or_else(|e| panic!("{e}"));
        let p = db.vote(p.id, "alice", 0).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(p.votes.len(), 0);
    }

    #[test]
    fn given_multi_poll_when_voting_two_options_then_both_counted() {
        let db = mem();
        let p = db
            .create_poll("bob", "pizza", &["a".to_string(), "b".to_string()], true)
            .unwrap_or_else(|e| panic!("{e}"));
        db.vote(p.id, "alice", 0).unwrap_or_else(|e| panic!("{e}"));
        let p = db.vote(p.id, "alice", 1).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(p.votes.len(), 2);
    }

    #[test]
    fn given_single_poll_when_voting_twice_then_replaced_and_multi_flag_false() {
        let db = mem();
        let p = db
            .create_poll("bob", "game", &["a".to_string(), "b".to_string()], false)
            .unwrap_or_else(|e| panic!("{e}"));
        assert!(!p.multi);
        db.vote(p.id, "alice", 0).unwrap_or_else(|e| panic!("{e}"));
        let p = db.vote(p.id, "alice", 1).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(p.votes.len(), 1);
        assert_eq!(p.votes[0].option_index, 1);
    }

    #[test]
    fn given_open_poll_when_adding_option_then_appended_and_returned() {
        let db = mem();
        let p = db
            .create_poll("bob", "pizza", &["a".to_string(), "b".to_string()], true)
            .unwrap_or_else(|e| panic!("{e}"));
        let p = db
            .add_option(p.id, "funghi")
            .unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(
            p.options,
            vec!["a".to_string(), "b".to_string(), "funghi".to_string()]
        );
    }

    #[test]
    fn given_closed_poll_when_adding_option_then_poll_closed_error() {
        let db = mem();
        let p = db
            .create_poll("bob", "t", &["a".to_string(), "b".to_string()], false)
            .unwrap_or_else(|e| panic!("{e}"));
        db.set_closed(p.id, true).unwrap_or_else(|e| panic!("{e}"));
        let err = db.add_option(p.id, "c").unwrap_err();
        assert!(matches!(err, StoreError::PollClosed));
    }

    #[test]
    fn given_poll_at_total_option_cap_when_adding_then_too_many_options() {
        let db = mem();
        let initial: Vec<String> = (0..10).map(|i| format!("o{i}")).collect();
        let p = db
            .create_poll("bob", "t", &initial, false)
            .unwrap_or_else(|e| panic!("{e}"));
        let mut p = p;
        for i in 10..crate::validate::MAX_TOTAL_OPTIONS {
            p = db
                .add_option(p.id, &format!("o{i}"))
                .unwrap_or_else(|e| panic!("{e}"));
        }
        assert_eq!(p.options.len(), crate::validate::MAX_TOTAL_OPTIONS);
        let err = db.add_option(p.id, "one too many").unwrap_err();
        assert!(matches!(err, StoreError::TooManyOptions));
    }

    #[test]
    fn given_v1_database_when_opening_then_schema_upgraded_and_existing_data_kept() {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let path =
            std::env::temp_dir().join(format!("lan-chatty-v1-{}-{nanos}.db", std::process::id()));
        let path_str = path.to_string_lossy().to_string();
        let _guard = TempDbGuard(path.clone()); // removes the temp file even on panic
        {
            let conn = Connection::open(&path).unwrap_or_else(|e| panic!("{e}"));
            conn.execute_batch(
                "CREATE TABLE messages (
                    id INTEGER PRIMARY KEY AUTOINCREMENT, author TEXT NOT NULL, text TEXT NOT NULL, ts INTEGER NOT NULL);
                CREATE TABLE polls (
                    id INTEGER PRIMARY KEY AUTOINCREMENT, author TEXT NOT NULL, title TEXT NOT NULL,
                    options TEXT NOT NULL, closed INTEGER NOT NULL DEFAULT 0, ts INTEGER NOT NULL);
                CREATE TABLE votes (
                    poll_id INTEGER NOT NULL REFERENCES polls(id) ON DELETE CASCADE,
                    author TEXT NOT NULL, option_index INTEGER NOT NULL, PRIMARY KEY (poll_id, author));
                INSERT INTO messages (author, text, ts) VALUES ('alice', 'old hello', 1);
                INSERT INTO polls (author, title, options, closed, ts) VALUES ('alice', 'old poll', '[\"a\",\"b\"]', 0, 1);
                INSERT INTO votes (poll_id, author, option_index) VALUES (1, 'bob', 0);",
            )
            .unwrap_or_else(|e| panic!("{e}"));
        }
        let db = Db::open(&path_str).unwrap_or_else(|e| panic!("{e}"));
        let msgs = db.last_messages(10).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(msgs.len(), 1);
        assert_eq!(msgs[0].text, "old hello");
        assert_eq!(msgs[0].kind, "chat");
        assert_eq!(msgs[0].image, None);
        let img = db
            .insert_image_message("alice", "upgraded", "image/gif", b"GIF89a")
            .unwrap_or_else(|e| panic!("{e}"));
        assert!(img.id > 1);
        assert!(db.image(img.id).unwrap_or_else(|e| panic!("{e}")).is_some());
        let poll = db.get_poll(1).unwrap_or_else(|e| panic!("{e}"));
        assert!(!poll.multi);
        assert_eq!(poll.votes.len(), 1);
        // new votes PK: a multi poll can hold two options for the same author
        let p = db
            .create_poll("alice", "multi", &["a".to_string(), "b".to_string()], true)
            .unwrap_or_else(|e| panic!("{e}"));
        db.vote(p.id, "bob", 0).unwrap_or_else(|e| panic!("{e}"));
        let p = db.vote(p.id, "bob", 1).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(p.votes.len(), 2);
        assert!(path.exists(), "db file should exist before cleanup");
    }
}

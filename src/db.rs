//! SQLite persistence. The whole chat history lives in one file inside the
//! container; when the container is removed, the chat is gone by design.

use rusqlite::{Connection, params};
use serde::Serialize;
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Debug)]
pub enum StoreError {
    Sql(rusqlite::Error),
    PollNotFound,
    PollClosed,
    OptionOutOfRange,
}

impl From<rusqlite::Error> for StoreError {
    fn from(e: rusqlite::Error) -> Self {
        StoreError::Sql(e)
    }
}

impl std::fmt::Display for StoreError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            StoreError::Sql(e) => write!(f, "database error: {e}"),
            StoreError::PollNotFound => write!(f, "poll not found"),
            StoreError::PollClosed => write!(f, "poll is closed"),
            StoreError::OptionOutOfRange => write!(f, "option index out of range"),
        }
    }
}

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct MessageRow {
    pub id: i64,
    pub author: String,
    pub text: String,
    pub ts: i64,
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
    pub ts: i64,
    pub votes: Vec<VoteRow>,
}

fn now_ts() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

pub struct Db {
    conn: Connection,
}

impl Db {
    pub fn open(path: &str) -> Result<Db, StoreError> {
        let conn = Connection::open(path)?;
        let db = Db { conn };
        db.conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS messages (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                author TEXT NOT NULL,
                text TEXT NOT NULL,
                ts INTEGER NOT NULL
            );
            CREATE TABLE IF NOT EXISTS polls (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                author TEXT NOT NULL,
                title TEXT NOT NULL,
                options TEXT NOT NULL,
                closed INTEGER NOT NULL DEFAULT 0,
                ts INTEGER NOT NULL
            );
            CREATE TABLE IF NOT EXISTS votes (
                poll_id INTEGER NOT NULL REFERENCES polls(id) ON DELETE CASCADE,
                author TEXT NOT NULL,
                option_index INTEGER NOT NULL,
                PRIMARY KEY (poll_id, author)
            );",
        )?;
        db.conn.execute_batch("PRAGMA foreign_keys = ON;")?;
        Ok(db)
    }

    pub fn in_memory() -> Result<Db, StoreError> {
        let conn = Connection::open_in_memory()?;
        let db = Db { conn };
        db.conn.execute_batch(
            "CREATE TABLE messages (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                author TEXT NOT NULL,
                text TEXT NOT NULL,
                ts INTEGER NOT NULL
            );
            CREATE TABLE polls (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                author TEXT NOT NULL,
                title TEXT NOT NULL,
                options TEXT NOT NULL,
                closed INTEGER NOT NULL DEFAULT 0,
                ts INTEGER NOT NULL
            );
            CREATE TABLE votes (
                poll_id INTEGER NOT NULL REFERENCES polls(id) ON DELETE CASCADE,
                author TEXT NOT NULL,
                option_index INTEGER NOT NULL,
                PRIMARY KEY (poll_id, author)
            );
            PRAGMA foreign_keys = ON;",
        )?;
        Ok(db)
    }

    pub fn insert_message(&self, author: &str, text: &str) -> Result<MessageRow, StoreError> {
        let ts = now_ts();
        self.conn.execute(
            "INSERT INTO messages (author, text, ts) VALUES (?1, ?2, ?3)",
            params![author, text, ts],
        )?;
        let id = self.conn.last_insert_rowid();
        Ok(MessageRow {
            id,
            author: author.to_string(),
            text: text.to_string(),
            ts,
        })
    }

    pub fn last_messages(&self, limit: i64) -> Result<Vec<MessageRow>, StoreError> {
        let mut stmt = self
            .conn
            .prepare("SELECT id, author, text, ts FROM messages ORDER BY id DESC LIMIT ?1")?;
        let rows = stmt.query_map(params![limit], |r| {
            Ok(MessageRow {
                id: r.get(0)?,
                author: r.get(1)?,
                text: r.get(2)?,
                ts: r.get(3)?,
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
    ) -> Result<PollRow, StoreError> {
        let options_json = serde_json::to_string(options)
            .map_err(|e| StoreError::Sql(rusqlite::Error::ToSqlConversionFailure(Box::new(e))))?;
        let ts = now_ts();
        self.conn.execute(
            "INSERT INTO polls (author, title, options, closed, ts) VALUES (?1, ?2, ?3, 0, ?4)",
            params![author, title, options_json, ts],
        )?;
        let id = self.conn.last_insert_rowid();
        Ok(PollRow {
            id,
            author: author.to_string(),
            title: title.to_string(),
            options: options.to_vec(),
            closed: false,
            ts,
            votes: vec![],
        })
    }

    fn poll_row(&self, id: i64) -> Result<PollRow, StoreError> {
        let mut stmt = self
            .conn
            .prepare("SELECT id, author, title, options, closed, ts FROM polls WHERE id = ?1")?;
        let mut row = stmt.query_map(params![id], |r| {
            let options_json: String = r.get(3)?;
            let options: Vec<String> = serde_json::from_str(&options_json).unwrap_or_default();
            Ok(PollRow {
                id: r.get(0)?,
                author: r.get(1)?,
                title: r.get(2)?,
                options,
                closed: r.get::<_, i64>(4)? != 0,
                ts: r.get(5)?,
                votes: vec![],
            })
        })?;
        match row.next() {
            Some(r) => Ok(r?),
            None => Err(StoreError::PollNotFound),
        }
    }

    fn attach_votes(&self, poll: &mut PollRow) -> Result<(), StoreError> {
        let mut stmt = self
            .conn
            .prepare("SELECT author, option_index FROM votes WHERE poll_id = ?1 ORDER BY author")?;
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
        let mut stmt = self
            .conn
            .prepare("SELECT id, author, title, options, closed, ts FROM polls ORDER BY id")?;
        let rows = stmt.query_map(params![], |r| {
            let options_json: String = r.get(3)?;
            let options: Vec<String> = serde_json::from_str(&options_json).unwrap_or_default();
            Ok(PollRow {
                id: r.get(0)?,
                author: r.get(1)?,
                title: r.get(2)?,
                options,
                closed: r.get::<_, i64>(4)? != 0,
                ts: r.get(5)?,
                votes: vec![],
            })
        })?;
        let mut out = vec![];
        for r in rows {
            let mut poll = r?;
            self.attach_votes(&mut poll)?;
            out.push(poll);
        }
        Ok(out)
    }

    pub fn vote(
        &self,
        poll_id: i64,
        author: &str,
        option_index: i64,
    ) -> Result<PollRow, StoreError> {
        let poll = self.poll_row(poll_id)?;
        if poll.closed {
            return Err(StoreError::PollClosed);
        }
        if option_index < 0 || option_index as usize >= poll.options.len() {
            return Err(StoreError::OptionOutOfRange);
        }
        self.conn.execute(
            "INSERT INTO votes (poll_id, author, option_index) VALUES (?1, ?2, ?3)
             ON CONFLICT (poll_id, author) DO UPDATE SET option_index = excluded.option_index",
            params![poll_id, author, option_index],
        )?;
        self.get_poll(poll_id)
    }

    pub fn set_closed(&self, poll_id: i64, closed: bool) -> Result<PollRow, StoreError> {
        let exists = self.poll_row(poll_id)?;
        let _ = exists;
        self.conn.execute(
            "UPDATE polls SET closed = ?1 WHERE id = ?2",
            params![if closed { 1 } else { 0 }, poll_id],
        )?;
        self.get_poll(poll_id)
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
    fn given_poll_when_voting_twice_then_vote_is_replaced_not_duplicated() {
        let db = mem();
        let p = db
            .create_poll(
                "bob",
                "pizza?",
                &["salami".to_string(), "hawaii".to_string()],
            )
            .unwrap_or_else(|e| panic!("{e}"));
        db.vote(p.id, "alice", 0).unwrap_or_else(|e| panic!("{e}"));
        let p = db.vote(p.id, "alice", 1).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(p.votes.len(), 1);
        assert_eq!(p.votes[0].option_index, 1);
    }

    #[test]
    fn given_two_users_when_both_vote_then_both_votes_present() {
        let db = mem();
        let p = db
            .create_poll("bob", "game?", &["a".to_string(), "b".to_string()])
            .unwrap_or_else(|e| panic!("{e}"));
        db.vote(p.id, "alice", 0).unwrap_or_else(|e| panic!("{e}"));
        let p = db.vote(p.id, "carol", 1).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(p.votes.len(), 2);
    }

    #[test]
    fn given_closed_poll_when_voting_then_poll_closed_error() {
        let db = mem();
        let p = db
            .create_poll("bob", "t", &["a".to_string(), "b".to_string()])
            .unwrap_or_else(|e| panic!("{e}"));
        db.set_closed(p.id, true).unwrap_or_else(|e| panic!("{e}"));
        let err = db.vote(p.id, "alice", 0).unwrap_err();
        assert!(matches!(err, StoreError::PollClosed));
    }

    #[test]
    fn given_poll_with_two_options_when_voting_index_5_then_out_of_range_error() {
        let db = mem();
        let p = db
            .create_poll("bob", "t", &["a".to_string(), "b".to_string()])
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
            .create_poll("bob", "t", &["a".to_string(), "b".to_string()])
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
            .create_poll("bob", "t", &["a".to_string(), "b".to_string()])
            .unwrap_or_else(|e| panic!("{e}"));
        db.vote(p.id, "alice", 1).unwrap_or_else(|e| panic!("{e}"));
        db.set_closed(p.id, true).unwrap_or_else(|e| panic!("{e}"));
        let polls = db.list_polls().unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(polls.len(), 1);
        assert!(polls[0].closed);
        assert_eq!(polls[0].votes.len(), 1);
        assert_eq!(polls[0].options, vec!["a".to_string(), "b".to_string()]);
    }
}

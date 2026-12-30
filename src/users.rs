//! Online user registry. Liveness is the SSE connection: register on connect,
//! unregister on disconnect. Keyed by session id, displayed as unique names.

use std::collections::{HashMap, HashSet};
use std::sync::Mutex;

pub struct OnlineUsers {
    sessions: Mutex<HashMap<String, String>>,
}

impl OnlineUsers {
    pub fn new() -> OnlineUsers {
        OnlineUsers {
            sessions: Mutex::new(HashMap::new()),
        }
    }

    pub fn register(&self, session: &str, name: &str) {
        match self.sessions.lock() {
            Ok(mut map) => {
                map.insert(session.to_string(), name.to_string());
            }
            Err(e) => tracing::error!(error = %e, "online users lock poisoned"),
        }
    }

    pub fn unregister(&self, session: &str) {
        match self.sessions.lock() {
            Ok(mut map) => {
                map.remove(session);
            }
            Err(e) => tracing::error!(error = %e, "online users lock poisoned"),
        }
    }

    pub fn rename(&self, session: &str, new_name: &str) {
        self.register(session, new_name);
    }

    pub fn names(&self) -> Vec<String> {
        match self.sessions.lock() {
            Ok(map) => {
                let mut set: HashSet<&str> = HashSet::new();
                for name in map.values() {
                    set.insert(name.as_str());
                }
                let mut out: Vec<String> = set.into_iter().map(|s| s.to_string()).collect();
                out.sort();
                out
            }
            Err(e) => {
                tracing::error!(error = %e, "online users lock poisoned");
                vec![]
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn given_two_sessions_same_name_when_listing_then_name_appears_once() {
        let users = OnlineUsers::new();
        users.register("s1", "alice");
        users.register("s2", "alice");
        users.register("s3", "bob");
        assert_eq!(users.names(), vec!["alice".to_string(), "bob".to_string()]);
    }

    #[test]
    fn given_registered_session_when_unregistering_then_name_is_gone() {
        let users = OnlineUsers::new();
        users.register("s1", "alice");
        users.unregister("s1");
        assert!(users.names().is_empty());
    }

    #[test]
    fn given_session_when_renamed_then_new_name_listed() {
        let users = OnlineUsers::new();
        users.register("s1", "alice");
        users.rename("s1", "alice2");
        assert_eq!(users.names(), vec!["alice2".to_string()]);
    }
}

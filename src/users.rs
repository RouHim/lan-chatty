//! Online user registry. Liveness is the SSE connection: register on connect,
//! unregister on disconnect. Keyed by session id, displayed as unique names.
//! A generation counter fixes the reconnect race: when an EventSource
//! reconnects with the same session id, the old connection's cleanup must not
//! remove the new registration.

use std::collections::{HashMap, HashSet};
use std::sync::Mutex;

struct Registry {
    sessions: HashMap<String, (String, u64)>,
    next_generation: u64,
}

pub struct OnlineUsers {
    inner: Mutex<Registry>,
}

impl OnlineUsers {
    pub fn new() -> OnlineUsers {
        OnlineUsers {
            inner: Mutex::new(Registry {
                sessions: HashMap::new(),
                next_generation: 1,
            }),
        }
    }

    /// Returns the generation of this registration (pass it to `unregister_if`)
    /// and whether the name was not online before this call — a real "joined",
    /// so reconnects and duplicate tabs with the same name stay silent.
    pub fn register(&self, session: &str, name: &str) -> (u64, bool) {
        match self.inner.lock() {
            Ok(mut reg) => {
                let generation = reg.next_generation;
                reg.next_generation += 1;
                let newly_online = !reg.sessions.values().any(|(n, _)| n == name);
                reg.sessions
                    .insert(session.to_string(), (name.to_string(), generation));
                (generation, newly_online)
            }
            Err(e) => {
                tracing::error!(error = %e, "online users lock poisoned");
                (0, false)
            }
        }
    }

    /// Returns true when this removal made the name disappear from the online
    /// list entirely — a real "left". Stale cleanups (generation mismatch)
    /// report false.
    pub fn unregister_if(&self, session: &str, generation: u64) -> bool {
        match self.inner.lock() {
            Ok(mut reg) => {
                let matches = match reg.sessions.get(session) {
                    Some((_, g)) => *g == generation,
                    None => false,
                };
                if !matches {
                    return false;
                }
                let name = match reg.sessions.get(session) {
                    Some((n, _)) => n.clone(),
                    None => return false,
                };
                reg.sessions.remove(session);
                !reg.sessions.values().any(|(other, _)| *other == name)
            }
            Err(e) => {
                tracing::error!(error = %e, "online users lock poisoned");
                false
            }
        }
    }

    pub fn names(&self) -> Vec<String> {
        match self.inner.lock() {
            Ok(reg) => {
                let mut set: HashSet<&str> = HashSet::new();
                for (name, _) in reg.sessions.values() {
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
    fn given_registered_session_when_unregistering_with_its_generation_then_name_is_gone() {
        let users = OnlineUsers::new();
        let (generation, _) = users.register("s1", "alice");
        users.unregister_if("s1", generation);
        assert!(users.names().is_empty());
    }

    #[test]
    fn given_reconnected_session_when_old_connection_unregisters_then_new_registration_survives() {
        let users = OnlineUsers::new();
        let (old_gen, _) = users.register("s1", "alice");
        let (new_gen, _) = users.register("s1", "alice2");
        users.unregister_if("s1", old_gen);
        assert_eq!(users.names(), vec!["alice2".to_string()]);
        users.unregister_if("s1", new_gen);
        assert!(users.names().is_empty());
    }

    #[test]
    fn given_fresh_registry_when_registering_a_name_then_newly_online_is_true() {
        let users = OnlineUsers::new();
        let (_, newly_online) = users.register("s1", "alice");
        assert!(newly_online);
    }

    #[test]
    fn given_name_already_online_via_another_session_when_registering_again_then_newly_online_is_false()
     {
        let users = OnlineUsers::new();
        users.register("s1", "alice");
        let (_, newly_online) = users.register("s2", "alice");
        assert!(!newly_online);
    }

    #[test]
    fn given_two_sessions_same_name_when_unregistering_one_then_name_not_absent() {
        let users = OnlineUsers::new();
        let (g1, _) = users.register("s1", "alice");
        let (g2, _) = users.register("s2", "alice");
        assert!(!users.unregister_if("s1", g1));
        assert!(users.unregister_if("s2", g2));
    }

    #[test]
    fn given_stale_generation_when_unregistering_then_name_not_absent() {
        let users = OnlineUsers::new();
        let (old_gen, _) = users.register("s1", "alice");
        let (new_gen, _) = users.register("s1", "alice");
        assert!(
            !users.unregister_if("s1", old_gen),
            "stale cleanup must not report a leave"
        );
        assert!(users.unregister_if("s1", new_gen));
    }
}

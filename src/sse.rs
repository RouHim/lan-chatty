//! Server-Sent Events hub. Each SSE connection gets an mpsc channel; broadcast
//! sends a formatted `event: ...\ndata: ...\n\n` frame and drops dead receivers.

use std::collections::HashMap;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};

pub struct Hub {
    senders: Mutex<HashMap<u64, Sender<String>>>,
    next_id: AtomicU64,
}

impl Hub {
    pub fn new() -> Hub {
        Hub {
            senders: Mutex::new(HashMap::new()),
            next_id: AtomicU64::new(1),
        }
    }

    pub fn subscribe(&self) -> (u64, Receiver<String>) {
        let (tx, rx) = channel();
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        match self.senders.lock() {
            Ok(mut map) => {
                map.insert(id, tx);
            }
            Err(e) => tracing::error!(error = %e, "sse hub lock poisoned"),
        }
        (id, rx)
    }

    pub fn unsubscribe(&self, id: u64) {
        match self.senders.lock() {
            Ok(mut map) => {
                map.remove(&id);
            }
            Err(e) => tracing::error!(error = %e, "sse hub lock poisoned"),
        }
    }

    pub fn broadcast(&self, event: &str, data: &str) {
        let frame = format!("event: {event}\ndata: {data}\n\n");
        match self.senders.lock() {
            Ok(mut map) => {
                map.retain(|_, tx| tx.send(frame.clone()).is_ok());
            }
            Err(e) => tracing::error!(error = %e, "sse hub lock poisoned"),
        }
    }

    pub fn broadcast_json<T: serde::Serialize>(&self, event: &str, value: &T) {
        match serde_json::to_string(value) {
            Ok(data) => self.broadcast(event, &data),
            Err(e) => tracing::error!(error = %e, "failed to serialize event payload"),
        }
    }

    #[cfg(test)]
    pub fn subscriber_count(&self) -> usize {
        match self.senders.lock() {
            Ok(map) => map.len(),
            Err(_) => 0,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn given_subscriber_when_broadcasting_then_frame_has_event_and_data() {
        let hub = Hub::new();
        let (_id, rx) = hub.subscribe();
        hub.broadcast("message", "{\"text\":\"hi\"}");
        let frame = rx
            .recv_timeout(Duration::from_secs(1))
            .unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(frame, "event: message\ndata: {\"text\":\"hi\"}\n\n");
    }

    #[test]
    fn given_two_subscribers_when_broadcasting_then_both_receive() {
        let hub = Hub::new();
        let (_a, rx_a) = hub.subscribe();
        let (_b, rx_b) = hub.subscribe();
        hub.broadcast("users", "[]");
        assert!(rx_a.recv_timeout(Duration::from_secs(1)).is_ok());
        assert!(rx_b.recv_timeout(Duration::from_secs(1)).is_ok());
    }

    #[test]
    fn given_unsubscribed_receiver_when_broadcasting_then_it_is_dropped_from_hub() {
        let hub = Hub::new();
        let (id, rx) = hub.subscribe();
        assert_eq!(hub.subscriber_count(), 1);
        drop(rx);
        hub.broadcast("ping", "{}");
        assert_eq!(hub.subscriber_count(), 0);
        hub.unsubscribe(id);
    }
}

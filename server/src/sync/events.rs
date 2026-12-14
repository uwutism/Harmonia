use crate::models::events::Event;
use tokio::sync::broadcast;

#[derive(Clone)]
pub struct SyncHub {
    sender: broadcast::Sender<Event>,
}

impl SyncHub {
    pub fn new() -> Self {
        let (sender, _) = broadcast::channel(64);
        Self { sender }
    }

    pub fn subscribe(&self) -> broadcast::Receiver<Event> {
        self.sender.subscribe()
    }

    pub fn publish(&self, event: Event) {
        let _ = self.sender.send(event);
    }
}

pub fn make_event(r#type: &str, revision: i64, data: serde_json::Value) -> Event {
    Event {
        r#type: r#type.to_string(),
        revision,
        timestamp: chrono::Utc::now().to_rfc3339(),
        data,
    }
}

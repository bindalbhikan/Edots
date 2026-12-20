//! A scripted transport: answers from a list, in order (tests and golden runs).

use std::collections::VecDeque;
use std::sync::Mutex;
use std::time::Duration;

use async_trait::async_trait;
use serde_json::Value;

use crate::router::{Reply, Transport};

#[derive(Default)]
pub struct Scripted {
    replies: Mutex<VecDeque<Reply>>,
    sent: Mutex<Vec<(String, Value)>>,
}

impl Scripted {
    pub fn new(replies: Vec<Reply>) -> Self {
        Self {
            replies: Mutex::new(replies.into()),
            sent: Mutex::new(Vec::new()),
        }
    }

    pub fn push(&self, reply: Reply) {
        self.replies
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push_back(reply);
    }

    /// The addresses called, in order.
    pub fn urls(&self) -> Vec<String> {
        self.sent
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .map(|(u, _)| u.clone())
            .collect()
    }

    /// The request bodies sent, in order.
    pub fn bodies(&self) -> Vec<Value> {
        self.sent
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .map(|(_, b)| b.clone())
            .collect()
    }
}

#[async_trait]
impl Transport for Scripted {
    async fn post(&self, url: &str, _key: &str, body: &Value, _timeout: Duration) -> Reply {
        self.sent
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push((url.into(), body.clone()));
        self.replies
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .pop_front()
            .unwrap_or(Reply::Failed("script ended".into()))
    }
}

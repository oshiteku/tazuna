//! Notification manager orchestrating all notification channels.
//!
//! Receives hook events and dispatches to enabled channels.

use std::collections::HashMap;

use tokio::sync::mpsc;
use tracing::{debug, warn};

use crate::config::NotificationConfig;
use crate::hooks::HookEvent;
use crate::notification::{TerminalBell, WebhookNotifier};
use crate::session::SessionId;

/// Notification status for TUI display
#[derive(Debug, Clone, Default)]
pub struct NotificationStatus {
    /// Number of pending notifications requiring attention
    pub pending_count: usize,
    /// Last event that required attention
    pub last_attention_event: Option<HookEvent>,
}

/// Central notification manager
pub struct NotificationManager {
    config: NotificationConfig,
    webhook: Option<WebhookNotifier>,
    session_names: HashMap<SessionId, String>,
    status: NotificationStatus,
    status_tx: Option<mpsc::Sender<NotificationStatus>>,
}

impl NotificationManager {
    /// Create new notification manager
    #[must_use]
    pub fn new(config: NotificationConfig) -> Self {
        let webhook = if config.webhook.enabled {
            Some(WebhookNotifier::new(&config.webhook))
        } else {
            None
        };

        Self {
            config,
            webhook,
            session_names: HashMap::new(),
            status: NotificationStatus::default(),
            status_tx: None,
        }
    }

    /// Set channel for status updates to TUI
    #[cfg(test)]
    pub(crate) fn set_status_channel(&mut self, tx: mpsc::Sender<NotificationStatus>) {
        self.status_tx = Some(tx);
    }

    /// Register session name for display
    pub fn register_session(&mut self, id: SessionId, name: String) {
        self.session_names.insert(id, name);
    }

    /// Unregister session
    pub fn unregister_session(&mut self, id: &SessionId) {
        self.session_names.remove(id);
    }

    /// Handle incoming hook event
    pub async fn handle(&mut self, event: HookEvent) {
        let session_name = self
            .session_names
            .get(&event.session_id)
            .cloned()
            .unwrap_or_else(|| event.session_id.to_string());

        debug!(
            "Handling {:?} event for session {}",
            event.event_type, session_name
        );

        // Terminal bell for attention events
        if event.requires_attention()
            && self.config.terminal_bell
            && let Err(e) = TerminalBell::ring()
        {
            warn!("Failed to ring terminal bell: {e}");
        }

        // Webhook notification
        if let Some(ref webhook) = self.webhook
            && let Err(e) = webhook.send(&event, &session_name).await
        {
            warn!("Webhook notification failed: {e}");
        }

        // Update status for TUI
        if event.requires_attention() {
            self.status.pending_count += 1;
            self.status.last_attention_event = Some(event);
            self.send_status_update().await;
        }
    }

    /// Clear pending notifications
    #[cfg(test)]
    pub(crate) async fn clear_pending(&mut self) {
        self.status.pending_count = 0;
        self.status.last_attention_event = None;
        self.send_status_update().await;
    }

    /// Acknowledge one pending notification
    #[cfg(test)]
    pub(crate) async fn acknowledge_one(&mut self) {
        if self.status.pending_count > 0 {
            self.status.pending_count -= 1;
            if self.status.pending_count == 0 {
                self.status.last_attention_event = None;
            }
            self.send_status_update().await;
        }
    }

    /// Get current status
    #[must_use]
    pub fn status(&self) -> &NotificationStatus {
        &self.status
    }

    /// Send status update to TUI
    async fn send_status_update(&self) {
        if let Some(ref tx) = self.status_tx
            && tx.send(self.status.clone()).await.is_err()
        {
            debug!("Status channel closed");
        }
    }
}

#[cfg(test)]
#[allow(clippy::expect_used)]
mod tests {
    use super::*;
    use crate::config::WebhookConfig;
    use serde_json::json;
    use uuid::Uuid;

    fn test_config() -> NotificationConfig {
        NotificationConfig {
            terminal_bell: false, // Disable for tests
            webhook: WebhookConfig::default(),
        }
    }

    fn test_session_id() -> SessionId {
        SessionId::from(Uuid::new_v4())
    }

    fn notification_event(session_id: SessionId) -> HookEvent {
        HookEvent::from_payload(
            session_id,
            json!({
                "hook_event_name": "Notification",
                "message": "Test notification"
            }),
        )
        .expect("create event")
    }

    fn pre_tool_event(session_id: SessionId) -> HookEvent {
        HookEvent::from_payload(
            session_id,
            json!({
                "hook_event_name": "PreToolUse",
                "tool_name": "Bash"
            }),
        )
        .expect("create event")
    }

    #[tokio::test]
    async fn handle_notification_increments_pending() {
        let mut manager = NotificationManager::new(test_config());
        let session_id = test_session_id();

        manager.register_session(session_id, "test".to_string());

        let event = notification_event(session_id);
        manager.handle(event).await;

        assert_eq!(manager.status().pending_count, 1);
        assert!(manager.status().last_attention_event.is_some());
    }

    #[tokio::test]
    async fn handle_pre_tool_does_not_increment() {
        let mut manager = NotificationManager::new(test_config());
        let session_id = test_session_id();

        manager.register_session(session_id, "test".to_string());

        let event = pre_tool_event(session_id);
        manager.handle(event).await;

        assert_eq!(manager.status().pending_count, 0);
        assert!(manager.status().last_attention_event.is_none());
    }

    #[tokio::test]
    async fn acknowledge_one_decrements() {
        let mut manager = NotificationManager::new(test_config());
        let session_id = test_session_id();

        manager.register_session(session_id, "test".to_string());

        // Add two notifications
        manager.handle(notification_event(session_id)).await;
        manager.handle(notification_event(session_id)).await;
        assert_eq!(manager.status().pending_count, 2);

        // Acknowledge one
        manager.acknowledge_one().await;
        assert_eq!(manager.status().pending_count, 1);
        assert!(manager.status().last_attention_event.is_some());

        // Acknowledge last
        manager.acknowledge_one().await;
        assert_eq!(manager.status().pending_count, 0);
        assert!(manager.status().last_attention_event.is_none());
    }

    #[tokio::test]
    async fn clear_pending_resets() {
        let mut manager = NotificationManager::new(test_config());
        let session_id = test_session_id();

        manager.register_session(session_id, "test".to_string());

        manager.handle(notification_event(session_id)).await;
        manager.handle(notification_event(session_id)).await;

        manager.clear_pending().await;

        assert_eq!(manager.status().pending_count, 0);
        assert!(manager.status().last_attention_event.is_none());
    }

    #[tokio::test]
    async fn status_channel_receives_updates() {
        let (tx, mut rx) = mpsc::channel(16);
        let mut manager = NotificationManager::new(test_config());
        manager.set_status_channel(tx);

        let session_id = test_session_id();
        manager.register_session(session_id, "test".to_string());

        manager.handle(notification_event(session_id)).await;

        let status = rx.recv().await.expect("receive status");
        assert_eq!(status.pending_count, 1);
    }

    #[test]
    fn register_unregister_session() {
        let mut manager = NotificationManager::new(test_config());
        let session_id = test_session_id();

        manager.register_session(session_id, "my-session".to_string());
        assert!(manager.session_names.contains_key(&session_id));

        manager.unregister_session(&session_id);
        assert!(!manager.session_names.contains_key(&session_id));
    }

    #[test]
    fn new_with_webhook_enabled() {
        let config = NotificationConfig {
            terminal_bell: false,
            webhook: WebhookConfig {
                enabled: true,
                url: "http://example.com/webhook".to_string(),
            },
        };
        let manager = NotificationManager::new(config);
        // Webhook should be Some when enabled
        assert!(manager.webhook.is_some());
    }

    #[test]
    fn new_with_webhook_disabled() {
        let config = NotificationConfig {
            terminal_bell: false,
            webhook: WebhookConfig {
                enabled: false,
                url: String::new(),
            },
        };
        let manager = NotificationManager::new(config);
        // Webhook should be None when disabled
        assert!(manager.webhook.is_none());
    }
}

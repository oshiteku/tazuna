//! Webhook notification via HTTP POST.
//!
//! Sends hook events to external services (Slack, Discord, etc.)

use serde::Serialize;
use tracing::{debug, error};

use crate::config::WebhookConfig;
use crate::error::NotificationError;
use crate::hooks::HookEvent;

/// Webhook notification sender
pub struct WebhookNotifier {
    client: reqwest::Client,
    url: String,
}

/// Webhook payload format
#[derive(Debug, Serialize)]
struct WebhookPayload {
    tool: String,
    event: String,
    session_id: String,
    session_name: String,
    message: String,
    timestamp: String,
}

impl WebhookNotifier {
    /// Create new webhook notifier
    #[must_use]
    pub fn new(config: &WebhookConfig) -> Self {
        Self {
            client: reqwest::Client::new(),
            url: config.url.clone(),
        }
    }

    /// Create with custom client (for testing)
    #[cfg(test)]
    #[must_use]
    pub(crate) fn with_client(client: reqwest::Client, url: String) -> Self {
        Self { client, url }
    }

    /// Send webhook notification
    pub async fn send(
        &self,
        event: &HookEvent,
        session_name: &str,
    ) -> Result<(), NotificationError> {
        let payload = Self::build_payload(event, session_name);

        debug!("Sending webhook to {}: {:?}", self.url, payload);

        let response = self
            .client
            .post(&self.url)
            .json(&payload)
            .send()
            .await
            .map_err(NotificationError::WebhookFailed)?;

        if !response.status().is_success() {
            error!("Webhook failed with status: {}", response.status());
        }

        Ok(())
    }

    /// Build webhook payload
    fn build_payload(event: &HookEvent, session_name: &str) -> WebhookPayload {
        let message = event
            .message()
            .unwrap_or_else(|| format!("{:?} event occurred", event.event_type));

        // Format timestamp as ISO 8601
        let timestamp = event
            .timestamp
            .duration_since(std::time::UNIX_EPOCH)
            .map_or_else(
                |_| "0".to_string(),
                |d| format!("{}.{:03}", d.as_secs(), d.subsec_millis()),
            );

        WebhookPayload {
            tool: "jinba".to_string(),
            event: event.event_type.as_hook_name().to_string(),
            session_id: event.session_id.to_string(),
            session_name: session_name.to_string(),
            message,
            timestamp,
        }
    }

    /// Get the configured URL
    #[cfg(test)]
    #[must_use]
    pub(crate) fn url(&self) -> &str {
        &self.url
    }
}

#[cfg(test)]
#[allow(clippy::expect_used)]
mod tests {
    use super::*;
    use crate::session::SessionId;
    use uuid::Uuid;

    fn test_session_id() -> SessionId {
        SessionId::from(Uuid::new_v4())
    }

    fn test_event(session_id: SessionId) -> HookEvent {
        HookEvent::from_payload(
            session_id,
            serde_json::json!({
                "hook_event_name": "Notification",
                "message": "Test notification"
            }),
        )
        .expect("create test event")
    }

    #[test]
    fn build_payload_notification() {
        let event = test_event(test_session_id());
        let payload = WebhookNotifier::build_payload(&event, "test-session");

        assert_eq!(payload.tool, "jinba");
        assert_eq!(payload.event, "Notification");
        assert_eq!(payload.session_name, "test-session");
        assert_eq!(payload.message, "Test notification");
        assert!(!payload.timestamp.is_empty());
    }

    #[test]
    fn build_payload_pre_tool_use() {
        let event = HookEvent::from_payload(
            test_session_id(),
            serde_json::json!({
                "hook_event_name": "PreToolUse",
                "tool_name": "Bash"
            }),
        )
        .expect("create event");
        let payload = WebhookNotifier::build_payload(&event, "my-session");

        assert_eq!(payload.event, "PreToolUse");
        assert_eq!(payload.message, "Tool: Bash");
    }

    #[test]
    fn url_accessor() {
        let config = WebhookConfig {
            enabled: true,
            url: "https://hooks.example.com/webhook".to_string(),
        };
        let notifier = WebhookNotifier::new(&config);
        assert_eq!(notifier.url(), "https://hooks.example.com/webhook");
    }

    #[test]
    fn with_client_constructor() {
        let client = reqwest::Client::new();
        let notifier = WebhookNotifier::with_client(client, "http://test.local".to_string());
        assert_eq!(notifier.url(), "http://test.local");
    }

    #[tokio::test]
    async fn send_success() {
        use wiremock::matchers::{method, path};
        use wiremock::{Mock, MockServer, ResponseTemplate};

        let mock_server = MockServer::start().await;

        Mock::given(method("POST"))
            .and(path("/webhook"))
            .respond_with(ResponseTemplate::new(200))
            .mount(&mock_server)
            .await;

        let notifier = WebhookNotifier::with_client(
            reqwest::Client::new(),
            format!("{}/webhook", mock_server.uri()),
        );

        let event = test_event(test_session_id());
        let result = notifier.send(&event, "test-session").await;

        assert!(result.is_ok());
    }

    #[tokio::test]
    async fn send_failure_response_still_ok() {
        use wiremock::matchers::{method, path};
        use wiremock::{Mock, MockServer, ResponseTemplate};

        let mock_server = MockServer::start().await;

        Mock::given(method("POST"))
            .and(path("/webhook"))
            .respond_with(ResponseTemplate::new(500))
            .mount(&mock_server)
            .await;

        let notifier = WebhookNotifier::with_client(
            reqwest::Client::new(),
            format!("{}/webhook", mock_server.uri()),
        );

        let event = test_event(test_session_id());
        // Note: send() returns Ok even on non-2xx responses (logs error internally)
        let result = notifier.send(&event, "test-session").await;

        assert!(result.is_ok());
    }
}

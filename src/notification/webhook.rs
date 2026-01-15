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

/// Webhook payload format (Slack-compatible)
#[derive(Debug, Serialize)]
struct WebhookPayload {
    /// Slack-required text field for message display
    text: String,
    tool: String,
    event: String,
    session_id: String,
    session_name: String,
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

        // Slack-compatible text field
        let text = format!("[tazuna] {session_name}: {message}");

        WebhookPayload {
            text,
            tool: "tazuna".to_string(),
            event: event.event_type.as_hook_name().to_string(),
            session_id: event.session_id.to_string(),
            session_name: session_name.to_string(),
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
    use rstest::rstest;
    use uuid::Uuid;

    fn test_session_id() -> SessionId {
        SessionId::from(Uuid::new_v4())
    }

    fn make_event(hook_name: &str, msg_or_tool: &str) -> HookEvent {
        let payload = if hook_name == "Notification" {
            serde_json::json!({"hook_event_name": hook_name, "message": msg_or_tool})
        } else {
            serde_json::json!({"hook_event_name": hook_name, "tool_name": msg_or_tool})
        };
        HookEvent::from_payload(test_session_id(), payload).expect("create event")
    }

    #[rstest]
    #[case("Notification", "Test msg", "Notification", "Test msg")]
    #[case("PreToolUse", "Bash", "PreToolUse", "Tool: Bash")]
    fn build_payload_cases(
        #[case] hook_name: &str,
        #[case] input: &str,
        #[case] expected_event: &str,
        #[case] expected_msg: &str,
    ) {
        let event = make_event(hook_name, input);
        let payload = WebhookNotifier::build_payload(&event, "my-session");

        assert_eq!(payload.tool, "tazuna");
        assert_eq!(payload.event, expected_event);
        // Slack-compatible text field format: "[tazuna] {session_name}: {message}"
        assert!(payload.text.contains("my-session"));
        assert!(payload.text.contains(expected_msg));
        assert!(!payload.timestamp.is_empty());
    }

    #[test]
    fn payload_has_slack_required_text_field() {
        let event = make_event("Notification", "Permission needed");
        let payload = WebhookNotifier::build_payload(&event, "test-session");

        // Slack requires `text` field with specific format
        assert!(!payload.text.is_empty());
        assert!(payload.text.starts_with("[tazuna]"));
        assert!(payload.text.contains("test-session"));
        assert!(payload.text.contains("Permission needed"));
    }

    #[test]
    fn url_accessor() {
        let config = WebhookConfig {
            enabled: true,
            url: "https://example.com".to_string(),
        };
        assert_eq!(WebhookNotifier::new(&config).url(), "https://example.com");
    }

    #[test]
    fn with_client_constructor() {
        let notifier =
            WebhookNotifier::with_client(reqwest::Client::new(), "http://test".to_string());
        assert_eq!(notifier.url(), "http://test");
    }

    #[rstest]
    #[case(200)]
    #[case(500)]
    #[tokio::test]
    async fn send_returns_ok(#[case] status: u16) {
        use wiremock::matchers::{method, path};
        use wiremock::{Mock, MockServer, ResponseTemplate};

        let mock_server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/webhook"))
            .respond_with(ResponseTemplate::new(status))
            .mount(&mock_server)
            .await;

        let notifier = WebhookNotifier::with_client(
            reqwest::Client::new(),
            format!("{}/webhook", mock_server.uri()),
        );
        assert!(
            notifier
                .send(&make_event("Notification", "Test"), "s")
                .await
                .is_ok()
        );
    }
}

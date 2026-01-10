//! Hook event types from Claude Code.
//!
//! Parsing and representation of hook events.

use std::time::SystemTime;

use serde::{Deserialize, Serialize};

use crate::error::HooksError;
use crate::session::SessionId;

/// Hook event types from Claude Code
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum HookEventType {
    /// Before tool execution
    PreToolUse,
    /// After tool execution
    PostToolUse,
    /// When permission is requested
    PermissionRequest,
    /// When notification occurs (`permission_prompt`, `idle_prompt`, etc.)
    Notification,
    /// When main agent completes
    Stop,
    /// When subagent completes
    SubagentStop,
    /// When session starts
    SessionStart,
    /// When session ends
    SessionEnd,
    /// When prompt is submitted
    UserPromptSubmit,
    /// Before compaction
    PreCompact,
}

impl HookEventType {
    /// All hook event types
    pub const ALL: &'static [Self] = &[
        Self::PreToolUse,
        Self::PostToolUse,
        Self::PermissionRequest,
        Self::Notification,
        Self::Stop,
        Self::SubagentStop,
        Self::SessionStart,
        Self::SessionEnd,
        Self::UserPromptSubmit,
        Self::PreCompact,
    ];

    /// Hook name as used in Claude Code settings.json
    #[must_use]
    pub fn as_hook_name(&self) -> &'static str {
        match self {
            Self::PreToolUse => "PreToolUse",
            Self::PostToolUse => "PostToolUse",
            Self::PermissionRequest => "PermissionRequest",
            Self::Notification => "Notification",
            Self::Stop => "Stop",
            Self::SubagentStop => "SubagentStop",
            Self::SessionStart => "SessionStart",
            Self::SessionEnd => "SessionEnd",
            Self::UserPromptSubmit => "UserPromptSubmit",
            Self::PreCompact => "PreCompact",
        }
    }
}

/// Internal hook event representation
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HookEvent {
    /// Session ID from environment
    pub session_id: SessionId,
    /// Event type
    pub event_type: HookEventType,
    /// Original Claude Code payload
    pub raw_payload: serde_json::Value,
    /// Event timestamp
    pub timestamp: SystemTime,
}

impl HookEvent {
    /// Parse from Claude Code JSON payload + session ID
    pub fn from_payload(
        session_id: SessionId,
        payload: serde_json::Value,
    ) -> Result<Self, HooksError> {
        let hook_name = payload
            .get("hook_event_name")
            .and_then(serde_json::Value::as_str)
            .ok_or_else(|| {
                HooksError::ParseFailed("missing 'hook_event_name' field".to_string())
            })?;

        let event_type = match hook_name {
            "PreToolUse" => HookEventType::PreToolUse,
            "PostToolUse" => HookEventType::PostToolUse,
            "PermissionRequest" => HookEventType::PermissionRequest,
            "Notification" => HookEventType::Notification,
            "Stop" => HookEventType::Stop,
            "SubagentStop" => HookEventType::SubagentStop,
            "SessionStart" => HookEventType::SessionStart,
            "SessionEnd" => HookEventType::SessionEnd,
            "UserPromptSubmit" => HookEventType::UserPromptSubmit,
            "PreCompact" => HookEventType::PreCompact,
            _ => {
                return Err(HooksError::ParseFailed(format!(
                    "unknown hook: {hook_name}"
                )));
            }
        };

        Ok(Self {
            session_id,
            event_type,
            raw_payload: payload,
            timestamp: SystemTime::now(),
        })
    }

    /// Extract notification message for display
    #[must_use]
    pub fn message(&self) -> Option<String> {
        match self.event_type {
            HookEventType::Notification => self
                .raw_payload
                .get("message")
                .and_then(serde_json::Value::as_str)
                .map(String::from),
            HookEventType::PreToolUse | HookEventType::PostToolUse => {
                let tool = self
                    .raw_payload
                    .get("tool_name")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or("unknown");
                Some(format!("Tool: {tool}"))
            }
            HookEventType::PermissionRequest => {
                let tool = self
                    .raw_payload
                    .get("tool_name")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or("unknown");
                Some(format!("Permission requested for: {tool}"))
            }
            HookEventType::Stop | HookEventType::SubagentStop => {
                let reason = self
                    .raw_payload
                    .get("reason")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or("completed");
                Some(format!("Agent stopped: {reason}"))
            }
            _ => None,
        }
    }

    /// Check if event requires user attention
    ///
    /// Only `Notification` requires attention because it covers user-facing cases:
    /// - `permission_prompt`: permission needed (same as `PermissionRequest`)
    /// - `idle_prompt`: Claude idle
    ///
    /// `PermissionRequest` is excluded to avoid duplicate notifications.
    #[must_use]
    pub fn requires_attention(&self) -> bool {
        matches!(self.event_type, HookEventType::Notification)
    }
}

#[cfg(test)]
#[allow(clippy::expect_used)]
mod tests {
    use super::*;
    use serde_json::json;
    use uuid::Uuid;

    fn test_session_id() -> SessionId {
        SessionId::from(Uuid::new_v4())
    }

    #[test]
    fn hook_event_type_serde_round_trip() {
        for event_type in HookEventType::ALL {
            let json = serde_json::to_string(event_type).expect("serialize");
            let parsed: HookEventType = serde_json::from_str(&json).expect("deserialize");
            assert_eq!(*event_type, parsed);
        }
    }

    #[test]
    fn hook_event_type_as_hook_name() {
        assert_eq!(HookEventType::PreToolUse.as_hook_name(), "PreToolUse");
        assert_eq!(HookEventType::PostToolUse.as_hook_name(), "PostToolUse");
        assert_eq!(
            HookEventType::PermissionRequest.as_hook_name(),
            "PermissionRequest"
        );
        assert_eq!(HookEventType::Notification.as_hook_name(), "Notification");
        assert_eq!(HookEventType::Stop.as_hook_name(), "Stop");
        assert_eq!(HookEventType::SubagentStop.as_hook_name(), "SubagentStop");
        assert_eq!(HookEventType::SessionStart.as_hook_name(), "SessionStart");
        assert_eq!(HookEventType::SessionEnd.as_hook_name(), "SessionEnd");
        assert_eq!(
            HookEventType::UserPromptSubmit.as_hook_name(),
            "UserPromptSubmit"
        );
        assert_eq!(HookEventType::PreCompact.as_hook_name(), "PreCompact");
    }

    #[test]
    fn from_payload_pre_tool_use() {
        let payload = json!({
            "hook_event_name": "PreToolUse",
            "tool_name": "Bash",
            "tool_input": {"command": "ls"}
        });
        let event = HookEvent::from_payload(test_session_id(), payload).expect("parse");
        assert_eq!(event.event_type, HookEventType::PreToolUse);
        assert_eq!(event.message(), Some("Tool: Bash".to_string()));
        assert!(!event.requires_attention());
    }

    #[test]
    fn from_payload_notification() {
        let payload = json!({
            "hook_event_name": "Notification",
            "type": "permission_prompt",
            "message": "Claude needs permission to use Bash"
        });
        let event = HookEvent::from_payload(test_session_id(), payload).expect("parse");
        assert_eq!(event.event_type, HookEventType::Notification);
        assert_eq!(
            event.message(),
            Some("Claude needs permission to use Bash".to_string())
        );
        assert!(event.requires_attention());
    }

    #[test]
    fn from_payload_permission_request() {
        let payload = json!({
            "hook_event_name": "PermissionRequest",
            "tool_name": "Edit",
            "permissions": ["write"]
        });
        let event = HookEvent::from_payload(test_session_id(), payload).expect("parse");
        assert_eq!(event.event_type, HookEventType::PermissionRequest);
        assert_eq!(
            event.message(),
            Some("Permission requested for: Edit".to_string())
        );
        // PermissionRequest should NOT require attention (Notification covers this)
        assert!(!event.requires_attention());
    }

    #[test]
    fn from_payload_stop() {
        let payload = json!({
            "hook_event_name": "Stop",
            "reason": "completed"
        });
        let event = HookEvent::from_payload(test_session_id(), payload).expect("parse");
        assert_eq!(event.event_type, HookEventType::Stop);
        assert_eq!(
            event.message(),
            Some("Agent stopped: completed".to_string())
        );
        assert!(!event.requires_attention());
    }

    #[test]
    fn from_payload_missing_hook_field() {
        let payload = json!({"tool_name": "Bash"});
        let result = HookEvent::from_payload(test_session_id(), payload);
        assert!(result.is_err());
    }

    #[test]
    fn from_payload_unknown_hook() {
        let payload = json!({"hook_event_name": "UnknownHook"});
        let result = HookEvent::from_payload(test_session_id(), payload);
        assert!(result.is_err());
    }

    #[test]
    fn all_hook_types_count() {
        assert_eq!(HookEventType::ALL.len(), 10);
    }

    #[test]
    fn session_start_no_message() {
        let payload = json!({"hook_event_name": "SessionStart"});
        let event = HookEvent::from_payload(test_session_id(), payload).expect("parse");
        assert_eq!(event.event_type, HookEventType::SessionStart);
        assert!(event.message().is_none());
        assert!(!event.requires_attention());
    }
}

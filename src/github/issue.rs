//! GitHub Issue types and fetching.

use serde::Deserialize;

use crate::error::GitHubError;

/// GitHub Issue representation
#[derive(Debug, Clone, Deserialize)]
pub struct GitHubIssue {
    /// Issue number
    pub number: u32,
    /// Issue title
    pub title: String,
    /// Issue body (may be empty)
    #[serde(default)]
    pub body: String,
    /// Labels attached to the issue
    #[serde(default)]
    pub labels: Vec<GitHubLabel>,
    /// Issue state (open/closed)
    #[serde(default)]
    pub state: IssueState,
}

/// GitHub label
#[derive(Debug, Clone, Deserialize)]
pub struct GitHubLabel {
    /// Label name
    pub name: String,
}

/// Issue state
#[derive(Debug, Clone, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "UPPERCASE")]
pub enum IssueState {
    /// Open issue
    #[default]
    Open,
    /// Closed issue
    Closed,
}

impl GitHubIssue {
    /// Returns label names as a vector of strings
    #[must_use]
    pub fn label_names(&self) -> Vec<&str> {
        self.labels.iter().map(|l| l.name.as_str()).collect()
    }

    /// Formats labels for display (e.g., "[bug, enhancement]")
    #[must_use]
    pub fn labels_display(&self) -> String {
        if self.labels.is_empty() {
            String::new()
        } else {
            let names: Vec<_> = self.labels.iter().map(|l| l.name.as_str()).collect();
            format!("[{}]", names.join(", "))
        }
    }
}

/// Fetches open issues from GitHub using `gh` CLI.
///
/// # Errors
///
/// Returns error if `gh` command fails or output parsing fails.
pub async fn fetch_issue_list() -> Result<Vec<GitHubIssue>, GitHubError> {
    use tokio::process::Command;

    let output = Command::new("gh")
        .args([
            "issue",
            "list",
            "--state",
            "open",
            "--json",
            "number,title,labels,state",
            "--limit",
            "50",
        ])
        .output()
        .await
        .map_err(|e| GitHubError::CommandFailed {
            command: "gh issue list".to_string(),
            source: e,
        })?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(GitHubError::CommandFailed {
            command: "gh issue list".to_string(),
            source: std::io::Error::other(stderr.to_string()),
        });
    }

    let issues: Vec<GitHubIssue> =
        serde_json::from_slice(&output.stdout).map_err(|e| GitHubError::ParseFailed {
            context: "issue list".to_string(),
            message: e.to_string(),
        })?;

    Ok(issues)
}

/// Fetches a single issue with full details.
///
/// # Errors
///
/// Returns error if `gh` command fails or output parsing fails.
pub async fn fetch_issue(number: u32) -> Result<GitHubIssue, GitHubError> {
    use tokio::process::Command;

    let output = Command::new("gh")
        .args([
            "issue",
            "view",
            &number.to_string(),
            "--json",
            "number,title,body,labels,state",
        ])
        .output()
        .await
        .map_err(|e| GitHubError::CommandFailed {
            command: format!("gh issue view {number}"),
            source: e,
        })?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(GitHubError::CommandFailed {
            command: format!("gh issue view {number}"),
            source: std::io::Error::other(stderr.to_string()),
        });
    }

    let issue: GitHubIssue =
        serde_json::from_slice(&output.stdout).map_err(|e| GitHubError::ParseFailed {
            context: format!("issue #{number}"),
            message: e.to_string(),
        })?;

    Ok(issue)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn github_issue_deserialize() {
        let json = r#"{
            "number": 22,
            "title": "GitHub Issue Integration",
            "body": "Add issue integration",
            "labels": [{"name": "enhancement"}],
            "state": "OPEN"
        }"#;

        let issue: GitHubIssue = serde_json::from_str(json).unwrap();
        assert_eq!(issue.number, 22);
        assert_eq!(issue.title, "GitHub Issue Integration");
        assert_eq!(issue.labels.len(), 1);
        assert_eq!(issue.labels[0].name, "enhancement");
        assert_eq!(issue.state, IssueState::Open);
    }

    #[test]
    fn github_issue_empty_labels() {
        let json = r#"{
            "number": 1,
            "title": "Test",
            "labels": []
        }"#;

        let issue: GitHubIssue = serde_json::from_str(json).unwrap();
        assert!(issue.labels.is_empty());
        assert_eq!(issue.labels_display(), "");
    }

    #[test]
    fn github_issue_labels_display() {
        let issue = GitHubIssue {
            number: 1,
            title: "Test".to_string(),
            body: String::new(),
            labels: vec![
                GitHubLabel {
                    name: "bug".to_string(),
                },
                GitHubLabel {
                    name: "enhancement".to_string(),
                },
            ],
            state: IssueState::Open,
        };

        assert_eq!(issue.labels_display(), "[bug, enhancement]");
    }

    #[test]
    fn github_issue_label_names() {
        let issue = GitHubIssue {
            number: 1,
            title: "Test".to_string(),
            body: String::new(),
            labels: vec![
                GitHubLabel {
                    name: "bug".to_string(),
                },
                GitHubLabel {
                    name: "docs".to_string(),
                },
            ],
            state: IssueState::Open,
        };

        let names = issue.label_names();
        assert_eq!(names, vec!["bug", "docs"]);
    }

    #[test]
    fn issue_state_default() {
        let state = IssueState::default();
        assert_eq!(state, IssueState::Open);
    }

    #[test]
    fn issue_state_closed_deserialize() {
        let json = r#"{
            "number": 1,
            "title": "Closed Issue",
            "state": "CLOSED"
        }"#;

        let issue: GitHubIssue = serde_json::from_str(json).unwrap();
        assert_eq!(issue.state, IssueState::Closed);
    }

    #[test]
    fn github_issue_missing_body() {
        // body field is optional with default
        let json = r#"{
            "number": 1,
            "title": "Test"
        }"#;

        let issue: GitHubIssue = serde_json::from_str(json).unwrap();
        assert_eq!(issue.body, "");
    }

    #[test]
    fn github_issue_missing_labels() {
        // labels field is optional with default
        let json = r#"{
            "number": 1,
            "title": "Test"
        }"#;

        let issue: GitHubIssue = serde_json::from_str(json).unwrap();
        assert!(issue.labels.is_empty());
    }

    #[test]
    fn github_issue_missing_state() {
        // state field is optional with default
        let json = r#"{
            "number": 1,
            "title": "Test"
        }"#;

        let issue: GitHubIssue = serde_json::from_str(json).unwrap();
        assert_eq!(issue.state, IssueState::Open);
    }
}

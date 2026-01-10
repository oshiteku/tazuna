//! GitHub integration module.
//!
//! Provides issue fetching and action generation using `gh` CLI and `claude -p`.

mod action;
mod issue;

pub use action::{ActionChoice, ActionType, generate_choices};
pub use issue::{GitHubIssue, GitHubLabel, IssueState, fetch_issue, fetch_issue_list};

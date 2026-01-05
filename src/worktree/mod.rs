//! Git worktree integration for session isolation.
//!
//! Provides worktree management for isolating Claude Code sessions.

mod native;

pub use native::NativeWorktreeManager;

use std::path::PathBuf;

use crate::error::WorktreeError;

/// Information about a managed worktree
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorktreeInfo {
    /// Session ID that owns this worktree
    pub session_id: String,
    /// Path to the worktree directory
    pub path: PathBuf,
    /// Branch name for this worktree
    pub branch: String,
}

/// Abstraction over git worktree operations
pub trait WorktreeManager: Send + Sync {
    /// Create a worktree for the given session
    ///
    /// # Arguments
    /// * `session_id` - Unique session identifier
    /// * `branch_name` - Optional branch name override (uses config prefix + `session_id` if None)
    ///
    /// # Returns
    /// Path to the created worktree
    fn create_worktree(
        &self,
        session_id: &str,
        branch_name: Option<&str>,
    ) -> Result<PathBuf, WorktreeError>;

    /// Remove a worktree for the given session
    fn remove_worktree(&self, session_id: &str) -> Result<(), WorktreeError>;

    /// List all managed worktrees
    fn list_worktrees(&self) -> Result<Vec<WorktreeInfo>, WorktreeError>;

    /// Check if the manager operates on a valid git repository
    fn is_git_repo(&self) -> bool;

    /// Get the worktree path for a session (without creating)
    fn worktree_path(&self, session_id: &str) -> PathBuf;
}

#[cfg(test)]
pub mod mock {
    use super::*;
    use std::collections::HashMap;
    use std::sync::Mutex;

    /// Mock worktree manager for testing
    #[derive(Debug)]
    pub struct MockWorktreeManager {
        worktrees: Mutex<HashMap<String, WorktreeInfo>>,
        is_repo: bool,
        repo_root: PathBuf,
        branch_prefix: String,
    }

    impl MockWorktreeManager {
        /// Create a new mock manager
        #[must_use]
        pub fn new(repo_root: PathBuf, is_repo: bool) -> Self {
            Self {
                worktrees: Mutex::new(HashMap::new()),
                is_repo,
                repo_root,
                branch_prefix: "jinba/".to_string(),
            }
        }

        /// Set branch prefix for testing
        #[must_use]
        pub fn with_branch_prefix(mut self, prefix: &str) -> Self {
            self.branch_prefix = prefix.to_string();
            self
        }
    }

    impl WorktreeManager for MockWorktreeManager {
        fn create_worktree(
            &self,
            session_id: &str,
            branch_name: Option<&str>,
        ) -> Result<PathBuf, WorktreeError> {
            if !self.is_repo {
                return Err(WorktreeError::NotGitRepo(self.repo_root.clone()));
            }

            let mut worktrees = self
                .worktrees
                .lock()
                .map_err(|_| WorktreeError::GitFailed("lock poisoned".into()))?;

            if worktrees.contains_key(session_id) {
                return Err(WorktreeError::WorktreeExists {
                    session_id: session_id.to_string(),
                });
            }

            let path = self.worktree_path(session_id);
            let branch = branch_name.map_or_else(
                || format!("{}{}", self.branch_prefix, session_id),
                String::from,
            );

            worktrees.insert(
                session_id.to_string(),
                WorktreeInfo {
                    session_id: session_id.to_string(),
                    path: path.clone(),
                    branch,
                },
            );

            Ok(path)
        }

        fn remove_worktree(&self, session_id: &str) -> Result<(), WorktreeError> {
            let mut worktrees = self
                .worktrees
                .lock()
                .map_err(|_| WorktreeError::GitFailed("lock poisoned".into()))?;

            worktrees
                .remove(session_id)
                .ok_or_else(|| WorktreeError::WorktreeNotFound {
                    session_id: session_id.to_string(),
                })?;

            Ok(())
        }

        fn list_worktrees(&self) -> Result<Vec<WorktreeInfo>, WorktreeError> {
            let worktrees = self
                .worktrees
                .lock()
                .map_err(|_| WorktreeError::GitFailed("lock poisoned".into()))?;

            Ok(worktrees.values().cloned().collect())
        }

        fn is_git_repo(&self) -> bool {
            self.is_repo
        }

        fn worktree_path(&self, session_id: &str) -> PathBuf {
            self.repo_root
                .join(".jinba")
                .join("worktrees")
                .join(session_id)
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::mock::MockWorktreeManager;
    use super::*;

    #[test]
    fn worktree_info_fields() {
        let info = WorktreeInfo {
            session_id: "test-123".to_string(),
            path: PathBuf::from("/repo/.jinba/worktrees/test-123"),
            branch: "jinba/test-123".to_string(),
        };
        assert_eq!(info.session_id, "test-123");
        assert_eq!(info.path, PathBuf::from("/repo/.jinba/worktrees/test-123"));
        assert_eq!(info.branch, "jinba/test-123");
    }

    #[test]
    fn mock_create_worktree_success() {
        let manager = MockWorktreeManager::new(PathBuf::from("/repo"), true);
        let path = manager.create_worktree("session-1", None).unwrap();
        assert_eq!(path, PathBuf::from("/repo/.jinba/worktrees/session-1"));
    }

    #[test]
    fn mock_create_worktree_with_custom_branch() {
        let manager = MockWorktreeManager::new(PathBuf::from("/repo"), true);
        let path = manager
            .create_worktree("session-1", Some("feature/custom"))
            .unwrap();
        assert_eq!(path, PathBuf::from("/repo/.jinba/worktrees/session-1"));

        let worktrees = manager.list_worktrees().unwrap();
        assert_eq!(worktrees.len(), 1);
        assert_eq!(worktrees[0].branch, "feature/custom");
    }

    #[test]
    fn mock_create_worktree_not_git_repo() {
        let manager = MockWorktreeManager::new(PathBuf::from("/not-repo"), false);
        let result = manager.create_worktree("session-1", None);
        assert!(matches!(result, Err(WorktreeError::NotGitRepo(_))));
    }

    #[test]
    fn mock_create_worktree_duplicate() {
        let manager = MockWorktreeManager::new(PathBuf::from("/repo"), true);
        manager.create_worktree("session-1", None).unwrap();

        let result = manager.create_worktree("session-1", None);
        assert!(matches!(
            result,
            Err(WorktreeError::WorktreeExists { session_id }) if session_id == "session-1"
        ));
    }

    #[test]
    fn mock_remove_worktree_success() {
        let manager = MockWorktreeManager::new(PathBuf::from("/repo"), true);
        manager.create_worktree("session-1", None).unwrap();

        assert!(manager.remove_worktree("session-1").is_ok());
        assert!(manager.list_worktrees().unwrap().is_empty());
    }

    #[test]
    fn mock_remove_worktree_not_found() {
        let manager = MockWorktreeManager::new(PathBuf::from("/repo"), true);
        let result = manager.remove_worktree("nonexistent");
        assert!(matches!(
            result,
            Err(WorktreeError::WorktreeNotFound { session_id }) if session_id == "nonexistent"
        ));
    }

    #[test]
    fn mock_list_worktrees_empty() {
        let manager = MockWorktreeManager::new(PathBuf::from("/repo"), true);
        let worktrees = manager.list_worktrees().unwrap();
        assert!(worktrees.is_empty());
    }

    #[test]
    fn mock_list_worktrees_multiple() {
        let manager = MockWorktreeManager::new(PathBuf::from("/repo"), true);
        manager.create_worktree("session-1", None).unwrap();
        manager.create_worktree("session-2", None).unwrap();
        manager.create_worktree("session-3", None).unwrap();

        let worktrees = manager.list_worktrees().unwrap();
        assert_eq!(worktrees.len(), 3);
    }

    #[test]
    fn mock_is_git_repo() {
        let manager_repo = MockWorktreeManager::new(PathBuf::from("/repo"), true);
        let manager_not_repo = MockWorktreeManager::new(PathBuf::from("/not-repo"), false);

        assert!(manager_repo.is_git_repo());
        assert!(!manager_not_repo.is_git_repo());
    }

    #[test]
    fn mock_worktree_path_format() {
        let manager = MockWorktreeManager::new(PathBuf::from("/my/repo"), true);
        let path = manager.worktree_path("abc-123");
        assert_eq!(path, PathBuf::from("/my/repo/.jinba/worktrees/abc-123"));
    }

    #[test]
    fn mock_with_branch_prefix() {
        let manager =
            MockWorktreeManager::new(PathBuf::from("/repo"), true).with_branch_prefix("feature/");
        manager.create_worktree("test", None).unwrap();

        let worktrees = manager.list_worktrees().unwrap();
        assert_eq!(worktrees[0].branch, "feature/test");
    }
}

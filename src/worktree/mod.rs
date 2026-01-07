//! Git worktree integration for session isolation.
//!
//! Provides worktree management for isolating Claude Code sessions.

mod native;

pub use native::NativeWorktreeManager;

use std::path::{Path, PathBuf};

use crate::config::PullStrategy;
use crate::error::WorktreeError;

/// Git repository status for worktree
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GitWorktreeStatus {
    /// Modified/staged files exist
    pub dirty: bool,
    /// Commits ahead of upstream
    pub ahead: u32,
    /// Commits behind upstream
    pub behind: u32,
    /// HEAD detached (no tracking branch)
    pub detached: bool,
    /// No upstream configured
    pub no_upstream: bool,
}

/// Information about a managed worktree
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorktreeInfo {
    /// Session ID that owns this worktree
    pub session_id: String,
    /// Path to the worktree directory
    pub path: PathBuf,
    /// Branch name for this worktree
    pub branch: String,
    /// Git status (dirty, ahead/behind, etc.)
    pub status: GitWorktreeStatus,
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
    /// Tuple of (worktree path, branch name)
    fn create_worktree(
        &self,
        session_id: &str,
        branch_name: Option<&str>,
    ) -> Result<(PathBuf, String), WorktreeError>;

    /// Remove a worktree for the given session
    fn remove_worktree(&self, session_id: &str) -> Result<(), WorktreeError>;

    /// List all managed worktrees
    fn list_worktrees(&self) -> Result<Vec<WorktreeInfo>, WorktreeError>;

    /// Check if the manager operates on a valid git repository
    fn is_git_repo(&self) -> bool;

    /// Get the worktree path for a session (without creating)
    fn worktree_path(&self, session_id: &str) -> PathBuf;

    /// Pull latest changes from remote
    ///
    /// # Arguments
    /// * `session_id` - Session/worktree identifier
    /// * `strategy` - Merge or rebase strategy
    fn git_pull(&self, session_id: &str, strategy: PullStrategy) -> Result<(), WorktreeError>;

    /// Remove a worktree by its path
    ///
    /// # Arguments
    /// * `path` - Path to the worktree directory
    fn remove_worktree_path(&self, path: &Path) -> Result<(), WorktreeError>;

    /// Pull latest changes from remote by path
    ///
    /// # Arguments
    /// * `path` - Path to the worktree directory
    /// * `strategy` - Merge or rebase strategy
    fn git_pull_path(&self, path: &Path, strategy: PullStrategy) -> Result<(), WorktreeError>;

    /// Get git status for a worktree by path
    ///
    /// # Arguments
    /// * `path` - Path to the worktree directory
    fn get_status(&self, path: &Path) -> Result<GitWorktreeStatus, WorktreeError>;

    /// Fetch from remote for a worktree by path
    ///
    /// # Arguments
    /// * `path` - Path to the worktree directory
    fn git_fetch(&self, path: &Path) -> Result<(), WorktreeError>;
}

#[cfg(test)]
pub mod mock {
    use super::*;
    use std::collections::HashMap;
    use std::path::Path;
    use std::sync::Mutex;

    /// Mock worktree manager for testing
    #[derive(Debug)]
    pub struct MockWorktreeManager {
        worktrees: Mutex<HashMap<String, WorktreeInfo>>,
        is_repo: bool,
        repo_name: String,
        base_path: PathBuf,
        branch_prefix: String,
    }

    impl MockWorktreeManager {
        /// Create a new mock manager
        #[must_use]
        pub fn new(repo_root: impl AsRef<Path>, is_repo: bool) -> Self {
            let repo_name = repo_root
                .as_ref()
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("unknown")
                .to_string();
            Self {
                worktrees: Mutex::new(HashMap::new()),
                is_repo,
                repo_name,
                base_path: PathBuf::from("/tmp/jinba/worktrees"),
                branch_prefix: "jinba/".to_string(),
            }
        }

        /// Set branch prefix for testing
        #[must_use]
        pub fn with_branch_prefix(mut self, prefix: &str) -> Self {
            self.branch_prefix = prefix.to_string();
            self
        }

        /// Set base path for testing
        #[must_use]
        pub fn with_base_path(mut self, base_path: PathBuf) -> Self {
            self.base_path = base_path;
            self
        }
    }

    impl WorktreeManager for MockWorktreeManager {
        fn create_worktree(
            &self,
            session_id: &str,
            branch_name: Option<&str>,
        ) -> Result<(PathBuf, String), WorktreeError> {
            if !self.is_repo {
                return Err(WorktreeError::NotGitRepo(PathBuf::from("/mock/repo")));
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
                    branch: branch.clone(),
                    status: GitWorktreeStatus::default(),
                },
            );

            Ok((path, branch))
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
            self.base_path.join(&self.repo_name).join(session_id)
        }

        fn git_pull(&self, session_id: &str, _strategy: PullStrategy) -> Result<(), WorktreeError> {
            let worktrees = self
                .worktrees
                .lock()
                .map_err(|_| WorktreeError::GitFailed("lock poisoned".into()))?;

            if !worktrees.contains_key(session_id) {
                return Err(WorktreeError::WorktreeNotFound {
                    session_id: session_id.to_string(),
                });
            }

            // Mock: always succeed for existing worktrees
            Ok(())
        }

        fn remove_worktree_path(&self, path: &Path) -> Result<(), WorktreeError> {
            let mut worktrees = self
                .worktrees
                .lock()
                .map_err(|_| WorktreeError::GitFailed("lock poisoned".into()))?;

            // Find worktree by path
            let session_id = worktrees
                .iter()
                .find(|(_, info)| info.path == path)
                .map(|(id, _)| id.clone());

            match session_id {
                Some(id) => {
                    worktrees.remove(&id);
                    Ok(())
                }
                None => Err(WorktreeError::WorktreePathNotFound {
                    path: path.to_path_buf(),
                }),
            }
        }

        fn git_pull_path(&self, path: &Path, _strategy: PullStrategy) -> Result<(), WorktreeError> {
            let worktrees = self
                .worktrees
                .lock()
                .map_err(|_| WorktreeError::GitFailed("lock poisoned".into()))?;

            // Find worktree by path
            let found = worktrees.iter().any(|(_, info)| info.path == path);

            if found {
                Ok(())
            } else {
                Err(WorktreeError::WorktreePathNotFound {
                    path: path.to_path_buf(),
                })
            }
        }

        fn get_status(&self, path: &Path) -> Result<GitWorktreeStatus, WorktreeError> {
            let worktrees = self
                .worktrees
                .lock()
                .map_err(|_| WorktreeError::GitFailed("lock poisoned".into()))?;

            // Find worktree by path and return its status
            worktrees
                .iter()
                .find(|(_, info)| info.path == path)
                .map(|(_, info)| info.status.clone())
                .ok_or_else(|| WorktreeError::WorktreePathNotFound {
                    path: path.to_path_buf(),
                })
        }

        fn git_fetch(&self, path: &Path) -> Result<(), WorktreeError> {
            let worktrees = self
                .worktrees
                .lock()
                .map_err(|_| WorktreeError::GitFailed("lock poisoned".into()))?;

            // Find worktree by path
            let found = worktrees.iter().any(|(_, info)| info.path == path);

            if found {
                // Mock: always succeed for existing worktrees
                Ok(())
            } else {
                Err(WorktreeError::WorktreePathNotFound {
                    path: path.to_path_buf(),
                })
            }
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::mock::MockWorktreeManager;
    use super::*;

    #[test]
    fn git_worktree_status_default() {
        let status = GitWorktreeStatus::default();
        assert!(!status.dirty);
        assert_eq!(status.ahead, 0);
        assert_eq!(status.behind, 0);
        assert!(!status.detached);
        assert!(!status.no_upstream);
    }

    #[test]
    fn git_worktree_status_equality() {
        let status1 = GitWorktreeStatus {
            dirty: true,
            ahead: 3,
            behind: 2,
            detached: false,
            no_upstream: false,
        };
        let status2 = GitWorktreeStatus {
            dirty: true,
            ahead: 3,
            behind: 2,
            detached: false,
            no_upstream: false,
        };
        assert_eq!(status1, status2);
    }

    #[test]
    fn worktree_info_fields() {
        let info = WorktreeInfo {
            session_id: "test-123".to_string(),
            path: PathBuf::from("/repo/.jinba/worktrees/test-123"),
            branch: "jinba/test-123".to_string(),
            status: GitWorktreeStatus::default(),
        };
        assert_eq!(info.session_id, "test-123");
        assert_eq!(info.path, PathBuf::from("/repo/.jinba/worktrees/test-123"));
        assert_eq!(info.branch, "jinba/test-123");
        assert!(!info.status.dirty);
    }

    #[test]
    fn mock_create_worktree_success() {
        let manager = MockWorktreeManager::new(PathBuf::from("/repo"), true);
        let (path, branch) = manager.create_worktree("session-1", None).unwrap();
        // base_path=/tmp/jinba/worktrees, repo_name=repo
        assert_eq!(path, PathBuf::from("/tmp/jinba/worktrees/repo/session-1"));
        assert_eq!(branch, "jinba/session-1");
    }

    #[test]
    fn mock_create_worktree_with_custom_branch() {
        let manager = MockWorktreeManager::new(PathBuf::from("/repo"), true);
        let (path, branch) = manager
            .create_worktree("session-1", Some("feature/custom"))
            .unwrap();
        assert_eq!(path, PathBuf::from("/tmp/jinba/worktrees/repo/session-1"));
        assert_eq!(branch, "feature/custom");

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
        let _ = manager.create_worktree("session-1", None).unwrap();

        let result = manager.create_worktree("session-1", None);
        assert!(matches!(
            result,
            Err(WorktreeError::WorktreeExists { session_id }) if session_id == "session-1"
        ));
    }

    #[test]
    fn mock_remove_worktree_success() {
        let manager = MockWorktreeManager::new(PathBuf::from("/repo"), true);
        let _ = manager.create_worktree("session-1", None).unwrap();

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
        let _ = manager.create_worktree("session-1", None).unwrap();
        let _ = manager.create_worktree("session-2", None).unwrap();
        let _ = manager.create_worktree("session-3", None).unwrap();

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
        // base_path=/tmp/jinba/worktrees, repo_name=repo
        assert_eq!(path, PathBuf::from("/tmp/jinba/worktrees/repo/abc-123"));
    }

    #[test]
    fn mock_with_branch_prefix() {
        let manager =
            MockWorktreeManager::new(PathBuf::from("/repo"), true).with_branch_prefix("feature/");
        let (_, branch) = manager.create_worktree("test", None).unwrap();
        assert_eq!(branch, "feature/test");

        let worktrees = manager.list_worktrees().unwrap();
        assert_eq!(worktrees[0].branch, "feature/test");
    }

    #[test]
    fn mock_git_pull_success() {
        use crate::config::PullStrategy;

        let manager = MockWorktreeManager::new(PathBuf::from("/repo"), true);
        let _ = manager.create_worktree("session-1", None).unwrap();

        // Both strategies should succeed for existing worktrees
        assert!(manager.git_pull("session-1", PullStrategy::Merge).is_ok());
        assert!(manager.git_pull("session-1", PullStrategy::Rebase).is_ok());
    }

    #[test]
    fn mock_git_pull_not_found() {
        use crate::config::PullStrategy;

        let manager = MockWorktreeManager::new(PathBuf::from("/repo"), true);
        let result = manager.git_pull("nonexistent", PullStrategy::Merge);

        assert!(matches!(
            result,
            Err(WorktreeError::WorktreeNotFound { session_id }) if session_id == "nonexistent"
        ));
    }

    #[test]
    fn mock_remove_worktree_path_success() {
        let manager = MockWorktreeManager::new(PathBuf::from("/repo"), true);
        let (path, _) = manager.create_worktree("session-1", None).unwrap();

        assert!(manager.remove_worktree_path(&path).is_ok());
        assert!(manager.list_worktrees().unwrap().is_empty());
    }

    #[test]
    fn mock_remove_worktree_path_not_found() {
        let manager = MockWorktreeManager::new(PathBuf::from("/repo"), true);
        let result = manager.remove_worktree_path(Path::new("/nonexistent/path"));

        assert!(matches!(
            result,
            Err(WorktreeError::WorktreePathNotFound { .. })
        ));
    }

    #[test]
    fn mock_git_pull_path_success() {
        use crate::config::PullStrategy;

        let manager = MockWorktreeManager::new(PathBuf::from("/repo"), true);
        let (path, _) = manager.create_worktree("session-1", None).unwrap();

        assert!(manager.git_pull_path(&path, PullStrategy::Merge).is_ok());
        assert!(manager.git_pull_path(&path, PullStrategy::Rebase).is_ok());
    }

    #[test]
    fn mock_git_pull_path_not_found() {
        use crate::config::PullStrategy;

        let manager = MockWorktreeManager::new(PathBuf::from("/repo"), true);
        let result = manager.git_pull_path(Path::new("/nonexistent/path"), PullStrategy::Merge);

        assert!(matches!(
            result,
            Err(WorktreeError::WorktreePathNotFound { .. })
        ));
    }

    #[test]
    fn mock_get_status_success() {
        let manager = MockWorktreeManager::new(PathBuf::from("/repo"), true);
        let (path, _) = manager.create_worktree("session-1", None).unwrap();

        let status = manager.get_status(&path).unwrap();
        // Default status from mock
        assert!(!status.dirty);
        assert_eq!(status.ahead, 0);
        assert_eq!(status.behind, 0);
    }

    #[test]
    fn mock_get_status_not_found() {
        let manager = MockWorktreeManager::new(PathBuf::from("/repo"), true);
        let result = manager.get_status(Path::new("/nonexistent/path"));

        assert!(matches!(
            result,
            Err(WorktreeError::WorktreePathNotFound { .. })
        ));
    }

    #[test]
    fn mock_git_fetch_success() {
        let manager = MockWorktreeManager::new(PathBuf::from("/repo"), true);
        let (path, _) = manager.create_worktree("session-1", None).unwrap();

        assert!(manager.git_fetch(&path).is_ok());
    }

    #[test]
    fn mock_git_fetch_not_found() {
        let manager = MockWorktreeManager::new(PathBuf::from("/repo"), true);
        let result = manager.git_fetch(Path::new("/nonexistent/path"));

        assert!(matches!(
            result,
            Err(WorktreeError::WorktreePathNotFound { .. })
        ));
    }
}

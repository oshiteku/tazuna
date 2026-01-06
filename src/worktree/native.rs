//! Native git worktree implementation.

use std::fs;
use std::path::PathBuf;
use std::process::Command;

use crate::config::{PullStrategy, WorktreeConfig};
use crate::error::WorktreeError;

use super::{WorktreeInfo, WorktreeManager};

/// Expand tilde in path string
fn expand_tilde(path: &str) -> PathBuf {
    if let Some(stripped) = path.strip_prefix("~/")
        && let Some(home) = dirs::home_dir()
    {
        return home.join(stripped);
    }
    PathBuf::from(path)
}

/// Native worktree manager using git CLI
#[derive(Debug)]
pub struct NativeWorktreeManager {
    repo_root: PathBuf,
    repo_name: String,
    base_path: PathBuf,
    config: WorktreeConfig,
}

impl NativeWorktreeManager {
    /// Create a new manager at the specified repository root
    ///
    /// # Errors
    /// - `NotGitRepo` if the path is not a git repository
    /// - `Io` if git command fails to execute
    pub fn new(repo_root: PathBuf, config: WorktreeConfig) -> Result<Self, WorktreeError> {
        let output = Command::new("git")
            .args(["rev-parse", "--git-dir"])
            .current_dir(&repo_root)
            .output()?;

        if !output.status.success() {
            return Err(WorktreeError::NotGitRepo(repo_root));
        }

        let repo_name = repo_root
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("unknown")
            .to_string();

        let base_path = expand_tilde(&config.base_path);

        Ok(Self {
            repo_root,
            repo_name,
            base_path,
            config,
        })
    }

    /// Discover the repository root from the current directory
    ///
    /// # Errors
    /// - `NotGitRepo` if not inside a git repository
    /// - `Io` if git command or `current_dir()` fails
    pub fn discover(config: WorktreeConfig) -> Result<Self, WorktreeError> {
        let output = Command::new("git")
            .args(["rev-parse", "--show-toplevel"])
            .output()?;

        if !output.status.success() {
            let cwd = std::env::current_dir()?;
            return Err(WorktreeError::NotGitRepo(cwd));
        }

        let root = String::from_utf8_lossy(&output.stdout).trim().to_string();
        Self::new(PathBuf::from(root), config)
    }

    /// Get the repository root path
    #[must_use]
    pub fn repo_root(&self) -> &PathBuf {
        &self.repo_root
    }

    /// Get the repository name (derived from `repo_root`)
    #[must_use]
    pub fn repo_name(&self) -> &str {
        &self.repo_name
    }

    /// Get the base path for worktrees
    #[must_use]
    pub fn base_path(&self) -> &PathBuf {
        &self.base_path
    }

    /// Generate branch name from session ID
    fn branch_name(&self, session_id: &str, custom: Option<&str>) -> String {
        custom.map_or_else(
            || format!("{}{}", self.config.branch_prefix, session_id),
            String::from,
        )
    }
}

/// Characters invalid for session IDs (git-invalid + space)
const INVALID_SESSION_CHARS: &[char] = &['~', '^', ':', '?', '*', '[', ']', ' '];

/// Validate session ID for safe use in paths and git branches
///
/// Returns `InvalidSessionId` if:
/// - Empty
/// - Contains path separators (`/`, `\`, `..`)
/// - Contains git-invalid characters (`~`, `^`, `:`, `?`, `*`, `[`, `]`, space, control chars)
fn validate_session_id(session_id: &str) -> Result<(), WorktreeError> {
    if session_id.is_empty() {
        return Err(WorktreeError::InvalidSessionId(
            "session ID cannot be empty".to_string(),
        ));
    }

    // Check for path traversal and separators
    if session_id.contains('/') || session_id.contains('\\') || session_id.contains("..") {
        return Err(WorktreeError::InvalidSessionId(format!(
            "session ID contains path separators: {session_id}"
        )));
    }

    // Check for git-invalid characters and control chars
    for c in session_id.chars() {
        if INVALID_SESSION_CHARS.contains(&c) || c.is_ascii_control() {
            return Err(WorktreeError::InvalidSessionId(format!(
                "session ID contains invalid character '{c}': {session_id}"
            )));
        }
    }

    Ok(())
}

impl WorktreeManager for NativeWorktreeManager {
    fn create_worktree(
        &self,
        session_id: &str,
        branch_name: Option<&str>,
    ) -> Result<PathBuf, WorktreeError> {
        validate_session_id(session_id)?;

        let worktree_path = self.worktree_path(session_id);
        let branch = self.branch_name(session_id, branch_name);

        // Ensure .jinba/worktrees/ exists
        let parent = worktree_path
            .parent()
            .ok_or_else(|| WorktreeError::InvalidPath(worktree_path.clone()))?;
        fs::create_dir_all(parent)?;

        // Check if worktree already exists
        if worktree_path.exists() {
            return Err(WorktreeError::WorktreeExists {
                session_id: session_id.to_string(),
            });
        }

        // git worktree add -b <branch> <path>
        let output = Command::new("git")
            .current_dir(&self.repo_root)
            .args(["worktree", "add", "-b", &branch])
            .arg(&worktree_path)
            .output()?;

        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            if stderr.contains("already exists") {
                return Err(WorktreeError::BranchExists(branch));
            }
            return Err(WorktreeError::GitFailed(stderr.trim().to_string()));
        }

        Ok(worktree_path)
    }

    fn remove_worktree(&self, session_id: &str) -> Result<(), WorktreeError> {
        let worktree_path = self.worktree_path(session_id);

        // Check if worktree exists
        if !worktree_path.exists() {
            return Err(WorktreeError::WorktreeNotFound {
                session_id: session_id.to_string(),
            });
        }

        // git worktree remove --force <path>
        let output = Command::new("git")
            .current_dir(&self.repo_root)
            .args(["worktree", "remove", "--force"])
            .arg(&worktree_path)
            .output()?;

        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            return Err(WorktreeError::GitFailed(stderr.trim().to_string()));
        }

        Ok(())
    }

    fn list_worktrees(&self) -> Result<Vec<WorktreeInfo>, WorktreeError> {
        let output = Command::new("git")
            .current_dir(&self.repo_root)
            .args(["worktree", "list", "--porcelain"])
            .output()?;

        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            return Err(WorktreeError::GitFailed(stderr.trim().to_string()));
        }

        let stdout = String::from_utf8_lossy(&output.stdout);
        let jinba_worktrees_dir = self.base_path.join(&self.repo_name);

        let mut worktrees = Vec::new();
        let mut current_path: Option<PathBuf> = None;
        let mut current_branch: Option<String> = None;

        let try_push_worktree =
            |worktrees: &mut Vec<WorktreeInfo>, path: PathBuf, branch: Option<String>| {
                if path.starts_with(&jinba_worktrees_dir)
                    && let Some(session_id) = path.file_name().and_then(|s| s.to_str())
                {
                    worktrees.push(WorktreeInfo {
                        session_id: session_id.to_string(),
                        path,
                        // Use "HEAD" for detached HEAD state
                        branch: branch.unwrap_or_else(|| "HEAD".to_string()),
                    });
                }
            };

        for line in stdout.lines() {
            if let Some(path_str) = line.strip_prefix("worktree ") {
                // Save previous worktree if it was in .jinba/worktrees/
                if let Some(path) = current_path.take() {
                    try_push_worktree(&mut worktrees, path, current_branch.take());
                }
                current_path = Some(PathBuf::from(path_str));
                current_branch = None;
            } else if let Some(branch_ref) = line.strip_prefix("branch ") {
                // Extract branch name from refs/heads/<branch>
                current_branch = Some(
                    branch_ref
                        .strip_prefix("refs/heads/")
                        .unwrap_or(branch_ref)
                        .to_string(),
                );
            }
        }

        // Handle last worktree
        if let Some(path) = current_path {
            try_push_worktree(&mut worktrees, path, current_branch);
        }

        Ok(worktrees)
    }

    fn is_git_repo(&self) -> bool {
        Command::new("git")
            .current_dir(&self.repo_root)
            .args(["rev-parse", "--git-dir"])
            .output()
            .is_ok_and(|output| output.status.success())
    }

    fn worktree_path(&self, session_id: &str) -> PathBuf {
        self.base_path.join(&self.repo_name).join(session_id)
    }

    fn git_pull(&self, session_id: &str, strategy: PullStrategy) -> Result<(), WorktreeError> {
        let worktree_path = self.worktree_path(session_id);

        // Check if worktree exists
        if !worktree_path.exists() {
            return Err(WorktreeError::WorktreeNotFound {
                session_id: session_id.to_string(),
            });
        }

        // Build git pull command based on strategy
        let mut args = vec!["pull"];
        if matches!(strategy, PullStrategy::Rebase) {
            args.push("--rebase");
        }

        let output = Command::new("git")
            .current_dir(&worktree_path)
            .args(&args)
            .output()?;

        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            return Err(WorktreeError::GitFailed(stderr.trim().to_string()));
        }

        Ok(())
    }
}

#[cfg(test)]
#[allow(clippy::expect_used)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use std::process::Command;
    use tempfile::TempDir;

    fn setup_git_repo() -> TempDir {
        let temp_dir = TempDir::new().expect("failed to create temp dir");

        // git init
        Command::new("git")
            .args(["init"])
            .current_dir(temp_dir.path())
            .output()
            .expect("failed to git init");

        // Configure git user for commits
        Command::new("git")
            .args(["config", "user.email", "test@test.com"])
            .current_dir(temp_dir.path())
            .output()
            .expect("failed to set git email");

        Command::new("git")
            .args(["config", "user.name", "Test User"])
            .current_dir(temp_dir.path())
            .output()
            .expect("failed to set git name");

        // Initial commit (required for worktree)
        Command::new("git")
            .args(["commit", "--allow-empty", "-m", "init"])
            .current_dir(temp_dir.path())
            .output()
            .expect("failed to create initial commit");

        temp_dir
    }

    #[test]
    fn new_not_git_repo() {
        let temp_dir = TempDir::new().unwrap();
        let config = WorktreeConfig::default();
        let result = NativeWorktreeManager::new(temp_dir.path().to_path_buf(), config);
        assert!(matches!(result, Err(WorktreeError::NotGitRepo(_))));
    }

    #[test]
    fn new_valid_repo() {
        let temp_dir = setup_git_repo();
        let config = WorktreeConfig::default();
        let manager = NativeWorktreeManager::new(temp_dir.path().to_path_buf(), config);
        assert!(manager.is_ok());
    }

    #[test]
    fn worktree_path_format() {
        let temp_dir = setup_git_repo();
        let config = WorktreeConfig::default();
        let manager = NativeWorktreeManager::new(temp_dir.path().to_path_buf(), config).unwrap();

        let path = manager.worktree_path("session-123");
        // New format: base_path/repo_name/session_id
        let expected = manager
            .base_path()
            .join(manager.repo_name())
            .join("session-123");
        assert_eq!(path, expected);
    }

    #[test]
    fn create_worktree_success() {
        let temp_dir = setup_git_repo();
        let config = WorktreeConfig::default();
        let manager = NativeWorktreeManager::new(temp_dir.path().to_path_buf(), config).unwrap();

        let path = manager.create_worktree("test-session", None).unwrap();

        assert!(path.exists());
        assert!(path.join(".git").exists()); // worktree marker
        // New format: base_path/repo_name/session_id
        let expected = manager
            .base_path()
            .join(manager.repo_name())
            .join("test-session");
        assert_eq!(path, expected);
    }

    #[test]
    fn create_worktree_custom_branch() {
        let temp_dir = setup_git_repo();
        let config = WorktreeConfig::default();
        let manager = NativeWorktreeManager::new(temp_dir.path().to_path_buf(), config).unwrap();

        manager
            .create_worktree("test-session", Some("feature/custom"))
            .unwrap();

        let worktrees = manager.list_worktrees().unwrap();
        assert_eq!(worktrees.len(), 1);
        assert_eq!(worktrees[0].branch, "feature/custom");
    }

    #[test]
    fn create_worktree_duplicate_session() {
        let temp_dir = setup_git_repo();
        let config = WorktreeConfig::default();
        let manager = NativeWorktreeManager::new(temp_dir.path().to_path_buf(), config).unwrap();

        manager.create_worktree("test-session", None).unwrap();
        let result = manager.create_worktree("test-session", None);

        assert!(matches!(
            result,
            Err(WorktreeError::WorktreeExists { session_id }) if session_id == "test-session"
        ));
    }

    #[test]
    fn create_worktree_branch_exists() {
        let temp_dir = setup_git_repo();
        let config = WorktreeConfig::default();
        let manager = NativeWorktreeManager::new(temp_dir.path().to_path_buf(), config).unwrap();

        // Create first worktree with default branch
        manager.create_worktree("session-1", None).unwrap();

        // Try to create second worktree with same branch name
        let result = manager.create_worktree("session-2", Some("jinba/session-1"));
        assert!(matches!(result, Err(WorktreeError::BranchExists(_))));
    }

    #[test]
    fn remove_worktree_success() {
        let temp_dir = setup_git_repo();
        let config = WorktreeConfig::default();
        let manager = NativeWorktreeManager::new(temp_dir.path().to_path_buf(), config).unwrap();

        let path = manager.create_worktree("test-session", None).unwrap();
        assert!(path.exists());

        manager.remove_worktree("test-session").unwrap();
        assert!(!path.exists());
    }

    #[test]
    fn remove_worktree_not_found() {
        let temp_dir = setup_git_repo();
        let config = WorktreeConfig::default();
        let manager = NativeWorktreeManager::new(temp_dir.path().to_path_buf(), config).unwrap();

        let result = manager.remove_worktree("nonexistent");
        assert!(matches!(
            result,
            Err(WorktreeError::WorktreeNotFound { session_id }) if session_id == "nonexistent"
        ));
    }

    #[test]
    fn list_worktrees_empty() {
        let temp_dir = setup_git_repo();
        let config = WorktreeConfig::default();
        let manager = NativeWorktreeManager::new(temp_dir.path().to_path_buf(), config).unwrap();

        let worktrees = manager.list_worktrees().unwrap();
        assert!(worktrees.is_empty());
    }

    #[test]
    fn list_worktrees_multiple() {
        let temp_dir = setup_git_repo();
        let config = WorktreeConfig::default();
        let manager = NativeWorktreeManager::new(temp_dir.path().to_path_buf(), config).unwrap();

        manager.create_worktree("session-1", None).unwrap();
        manager.create_worktree("session-2", None).unwrap();

        let worktrees = manager.list_worktrees().unwrap();
        assert_eq!(worktrees.len(), 2);

        let session_ids: Vec<_> = worktrees.iter().map(|w| w.session_id.as_str()).collect();
        assert!(session_ids.contains(&"session-1"));
        assert!(session_ids.contains(&"session-2"));
    }

    #[test]
    fn is_git_repo_true() {
        let temp_dir = setup_git_repo();
        let config = WorktreeConfig::default();
        let manager = NativeWorktreeManager::new(temp_dir.path().to_path_buf(), config).unwrap();

        assert!(manager.is_git_repo());
    }

    #[test]
    fn branch_naming_with_config_prefix() {
        let temp_dir = setup_git_repo();
        let config = WorktreeConfig {
            auto_cleanup: false,
            branch_prefix: "wt/".to_string(),
            ..Default::default()
        };
        let manager = NativeWorktreeManager::new(temp_dir.path().to_path_buf(), config).unwrap();

        manager.create_worktree("test", None).unwrap();

        let worktrees = manager.list_worktrees().unwrap();
        assert_eq!(worktrees[0].branch, "wt/test");
    }

    #[test]
    fn validate_session_id_empty() {
        let temp_dir = setup_git_repo();
        let config = WorktreeConfig::default();
        let manager = NativeWorktreeManager::new(temp_dir.path().to_path_buf(), config).unwrap();

        let result = manager.create_worktree("", None);
        assert!(matches!(result, Err(WorktreeError::InvalidSessionId(_))));
    }

    #[test]
    fn validate_session_id_path_separator() {
        let temp_dir = setup_git_repo();
        let config = WorktreeConfig::default();
        let manager = NativeWorktreeManager::new(temp_dir.path().to_path_buf(), config).unwrap();

        let result = manager.create_worktree("../evil", None);
        assert!(matches!(result, Err(WorktreeError::InvalidSessionId(_))));

        let result = manager.create_worktree("foo/bar", None);
        assert!(matches!(result, Err(WorktreeError::InvalidSessionId(_))));
    }

    #[test]
    fn validate_session_id_git_invalid_chars() {
        let temp_dir = setup_git_repo();
        let config = WorktreeConfig::default();
        let manager = NativeWorktreeManager::new(temp_dir.path().to_path_buf(), config).unwrap();

        for invalid in ["a~b", "a^b", "a:b", "a?b", "a*b", "a[b", "a]b", "a b"] {
            let result = manager.create_worktree(invalid, None);
            assert!(
                matches!(result, Err(WorktreeError::InvalidSessionId(_))),
                "expected InvalidSessionId for '{invalid}'"
            );
        }
    }

    #[test]
    fn validate_session_id_valid() {
        let temp_dir = setup_git_repo();
        let config = WorktreeConfig::default();
        let manager = NativeWorktreeManager::new(temp_dir.path().to_path_buf(), config).unwrap();

        // Valid session IDs
        let result = manager.create_worktree("valid-session-123", None);
        assert!(result.is_ok());

        let result = manager.create_worktree("session_with_underscores", None);
        assert!(result.is_ok());

        let result = manager.create_worktree("SessionWithCaps", None);
        assert!(result.is_ok());
    }

    #[test]
    fn git_pull_worktree_not_found() {
        let temp_dir = setup_git_repo();
        let config = WorktreeConfig::default();
        let manager = NativeWorktreeManager::new(temp_dir.path().to_path_buf(), config).unwrap();

        let result = manager.git_pull("nonexistent", PullStrategy::Merge);
        assert!(matches!(
            result,
            Err(WorktreeError::WorktreeNotFound { session_id }) if session_id == "nonexistent"
        ));
    }

    #[test]
    fn git_pull_no_remote() {
        // Local repo without remote - git pull will fail
        let temp_dir = setup_git_repo();
        let config = WorktreeConfig::default();
        let manager = NativeWorktreeManager::new(temp_dir.path().to_path_buf(), config).unwrap();

        manager.create_worktree("test-session", None).unwrap();

        // Without a remote, git pull should fail with GitFailed
        let result = manager.git_pull("test-session", PullStrategy::Merge);
        assert!(matches!(result, Err(WorktreeError::GitFailed(_))));

        // Same for rebase
        let result = manager.git_pull("test-session", PullStrategy::Rebase);
        assert!(matches!(result, Err(WorktreeError::GitFailed(_))));
    }
}

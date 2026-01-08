//! Native git worktree implementation.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use uuid::Uuid;

use crate::config::{PullStrategy, WorktreeConfig};
use crate::error::WorktreeError;

use super::{GitWorktreeStatus, WorktreeInfo, WorktreeManager};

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

    /// Discover the main repository root from the current directory
    ///
    /// Works correctly even when called from inside a worktree,
    /// by using `git-common-dir` to find the shared `.git` directory.
    ///
    /// # Errors
    /// - `NotGitRepo` if not inside a git repository
    /// - `InvalidPath` if cannot determine main repo root
    /// - `Io` if git command fails
    pub fn discover(config: WorktreeConfig) -> Result<Self, WorktreeError> {
        // Use git-common-dir to find shared .git directory
        // This always points to main repo's .git, even from worktree
        let output = Command::new("git")
            .args(["rev-parse", "--path-format=absolute", "--git-common-dir"])
            .output()?;

        if !output.status.success() {
            let cwd = std::env::current_dir()?;
            return Err(WorktreeError::NotGitRepo(cwd));
        }

        // git-common-dir → /path/to/main-repo/.git
        // parent()       → /path/to/main-repo
        let git_common_dir = PathBuf::from(String::from_utf8_lossy(&output.stdout).trim());
        let main_repo_root = git_common_dir
            .parent()
            .ok_or_else(|| WorktreeError::InvalidPath(git_common_dir.clone()))?
            .to_path_buf();

        Self::new(main_repo_root, config)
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

/// Parse git status --porcelain output to determine if repo is dirty
fn parse_git_status_dirty(output: &str) -> bool {
    !output.trim().is_empty()
}

/// Parse git rev-parse --abbrev-ref HEAD output to detect detached HEAD
fn parse_git_detached(output: &str) -> bool {
    output.trim() == "HEAD"
}

/// Parse git rev-list --count output to u32
fn parse_rev_list_count(output: &str) -> u32 {
    output.trim().parse().unwrap_or(0)
}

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
    ) -> Result<(PathBuf, String), WorktreeError> {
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

        Ok((worktree_path, branch))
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

        let mut worktrees = Vec::new();
        let mut current_path: Option<PathBuf> = None;
        let mut current_branch: Option<String> = None;

        let push_worktree =
            |worktrees: &mut Vec<WorktreeInfo>, path: PathBuf, branch: Option<String>| {
                let detached = branch.is_none();
                worktrees.push(WorktreeInfo {
                    session_id: Uuid::new_v4().to_string(),
                    path,
                    // Use "HEAD" for detached HEAD state
                    branch: branch.unwrap_or_else(|| "HEAD".to_string()),
                    status: GitWorktreeStatus {
                        detached,
                        ..Default::default()
                    },
                });
            };

        for line in stdout.lines() {
            if let Some(path_str) = line.strip_prefix("worktree ") {
                // Save previous worktree
                if let Some(path) = current_path.take() {
                    push_worktree(&mut worktrees, path, current_branch.take());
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
            push_worktree(&mut worktrees, path, current_branch);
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

    fn remove_worktree_path(&self, path: &Path) -> Result<(), WorktreeError> {
        if !path.exists() {
            return Err(WorktreeError::WorktreePathNotFound {
                path: path.to_path_buf(),
            });
        }

        // git worktree remove --force <path>
        let output = Command::new("git")
            .current_dir(&self.repo_root)
            .args(["worktree", "remove", "--force"])
            .arg(path)
            .output()?;

        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            return Err(WorktreeError::GitFailed(stderr.trim().to_string()));
        }

        Ok(())
    }

    fn git_pull_path(&self, path: &Path, strategy: PullStrategy) -> Result<(), WorktreeError> {
        if !path.exists() {
            return Err(WorktreeError::WorktreePathNotFound {
                path: path.to_path_buf(),
            });
        }

        // Build git pull command based on strategy
        let mut args = vec!["pull"];
        if matches!(strategy, PullStrategy::Rebase) {
            args.push("--rebase");
        }

        let output = Command::new("git").current_dir(path).args(&args).output()?;

        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            return Err(WorktreeError::GitFailed(stderr.trim().to_string()));
        }

        Ok(())
    }

    fn get_status(&self, path: &Path) -> Result<GitWorktreeStatus, WorktreeError> {
        if !path.exists() {
            return Err(WorktreeError::WorktreePathNotFound {
                path: path.to_path_buf(),
            });
        }

        // 1. Check dirty status: git status --porcelain
        let status_output = Command::new("git")
            .current_dir(path)
            .args(["status", "--porcelain"])
            .output()?;

        let dirty = if status_output.status.success() {
            parse_git_status_dirty(&String::from_utf8_lossy(&status_output.stdout))
        } else {
            false
        };

        // 2. Check detached HEAD: git rev-parse --abbrev-ref HEAD
        let head_output = Command::new("git")
            .current_dir(path)
            .args(["rev-parse", "--abbrev-ref", "HEAD"])
            .output()?;

        let detached = if head_output.status.success() {
            parse_git_detached(&String::from_utf8_lossy(&head_output.stdout))
        } else {
            false
        };

        // 3. Check ahead/behind: git rev-list --count HEAD..@{u} and @{u}..HEAD
        //    These will fail if no upstream is configured
        let behind_output = Command::new("git")
            .current_dir(path)
            .args(["rev-list", "--count", "HEAD..@{u}"])
            .output()?;

        let ahead_output = Command::new("git")
            .current_dir(path)
            .args(["rev-list", "--count", "@{u}..HEAD"])
            .output()?;

        let (ahead, behind, no_upstream) =
            if behind_output.status.success() && ahead_output.status.success() {
                (
                    parse_rev_list_count(&String::from_utf8_lossy(&ahead_output.stdout)),
                    parse_rev_list_count(&String::from_utf8_lossy(&behind_output.stdout)),
                    false,
                )
            } else {
                // No upstream configured
                (0, 0, true)
            };

        Ok(GitWorktreeStatus {
            dirty,
            ahead,
            behind,
            detached,
            no_upstream,
        })
    }

    fn git_fetch(&self, path: &Path) -> Result<(), WorktreeError> {
        if !path.exists() {
            return Err(WorktreeError::WorktreePathNotFound {
                path: path.to_path_buf(),
            });
        }

        let output = Command::new("git")
            .current_dir(path)
            .args(["fetch", "--quiet"])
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

        let (path, branch) = manager.create_worktree("test-session", None).unwrap();

        assert!(path.exists());
        assert!(path.join(".git").exists()); // worktree marker
        // New format: base_path/repo_name/session_id
        let expected = manager
            .base_path()
            .join(manager.repo_name())
            .join("test-session");
        assert_eq!(path, expected);
        assert_eq!(branch, "jinba/test-session");
    }

    #[test]
    fn create_worktree_custom_branch() {
        let temp_dir = setup_git_repo();
        let config = WorktreeConfig::default();
        let manager = NativeWorktreeManager::new(temp_dir.path().to_path_buf(), config).unwrap();

        let (_, branch) = manager
            .create_worktree("test-session", Some("feature/custom"))
            .unwrap();

        assert_eq!(branch, "feature/custom");
        let worktrees = manager.list_worktrees().unwrap();
        // 1 main + 1 created = 2
        assert_eq!(worktrees.len(), 2);
        let wt = worktrees.iter().find(|w| w.branch == "feature/custom");
        assert!(
            wt.is_some(),
            "Expected worktree with branch 'feature/custom'"
        );
    }

    #[test]
    fn create_worktree_duplicate_session() {
        let temp_dir = setup_git_repo();
        let config = WorktreeConfig::default();
        let manager = NativeWorktreeManager::new(temp_dir.path().to_path_buf(), config).unwrap();

        let _ = manager.create_worktree("test-session", None).unwrap();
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
        let _ = manager.create_worktree("session-1", None).unwrap();

        // Try to create second worktree with same branch name
        let result = manager.create_worktree("session-2", Some("jinba/session-1"));
        assert!(matches!(result, Err(WorktreeError::BranchExists(_))));
    }

    #[test]
    fn remove_worktree_success() {
        let temp_dir = setup_git_repo();
        let config = WorktreeConfig::default();
        let manager = NativeWorktreeManager::new(temp_dir.path().to_path_buf(), config).unwrap();

        let (path, _) = manager.create_worktree("test-session", None).unwrap();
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
    fn list_worktrees_includes_main() {
        let temp_dir = setup_git_repo();
        let config = WorktreeConfig::default();
        let manager = NativeWorktreeManager::new(temp_dir.path().to_path_buf(), config).unwrap();

        let worktrees = manager.list_worktrees().unwrap();
        // Main worktree is always included
        assert_eq!(worktrees.len(), 1);
        assert_eq!(worktrees[0].path, temp_dir.path());
    }

    #[test]
    fn list_worktrees_multiple() {
        let temp_dir = setup_git_repo();
        let config = WorktreeConfig::default();
        let manager = NativeWorktreeManager::new(temp_dir.path().to_path_buf(), config).unwrap();

        let _ = manager.create_worktree("session-1", None).unwrap();
        let _ = manager.create_worktree("session-2", None).unwrap();

        let worktrees = manager.list_worktrees().unwrap();
        // 1 main + 2 created = 3
        assert_eq!(worktrees.len(), 3);

        // Session IDs are UUIDs, verify all unique
        let session_ids: Vec<_> = worktrees.iter().map(|w| w.session_id.as_str()).collect();
        let unique_count = session_ids
            .iter()
            .collect::<std::collections::HashSet<_>>()
            .len();
        assert_eq!(unique_count, 3);

        // Verify each session_id is valid UUID format
        for id in &session_ids {
            assert!(Uuid::parse_str(id).is_ok(), "Invalid UUID: {id}");
        }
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

        let (_, branch) = manager.create_worktree("test", None).unwrap();
        assert_eq!(branch, "wt/test");

        let worktrees = manager.list_worktrees().unwrap();
        let wt = worktrees.iter().find(|w| w.branch == "wt/test");
        assert!(wt.is_some(), "Expected worktree with branch 'wt/test'");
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

        let _ = manager.create_worktree("test-session", None).unwrap();

        // Without a remote, git pull should fail with GitFailed
        let result = manager.git_pull("test-session", PullStrategy::Merge);
        assert!(matches!(result, Err(WorktreeError::GitFailed(_))));

        // Same for rebase
        let result = manager.git_pull("test-session", PullStrategy::Rebase);
        assert!(matches!(result, Err(WorktreeError::GitFailed(_))));
    }

    #[test]
    fn discover_from_worktree_finds_main_repo() {
        let temp_dir = setup_git_repo();
        let config = WorktreeConfig::default();

        // Create manager from main repo
        let main_manager =
            NativeWorktreeManager::new(temp_dir.path().to_path_buf(), config.clone()).unwrap();

        // Create a worktree
        let (worktree_path, _) = main_manager.create_worktree("test-wt", None).unwrap();

        // Save original cwd to restore later
        let original_cwd = std::env::current_dir().unwrap();

        // Now discover from inside worktree
        std::env::set_current_dir(&worktree_path).unwrap();
        let discovered = NativeWorktreeManager::discover(config).unwrap();

        // Restore cwd before assertions (for cleanup)
        std::env::set_current_dir(&original_cwd).unwrap();

        // CRITICAL: discovered.repo_root should be MAIN repo, not worktree
        assert_eq!(discovered.repo_root(), temp_dir.path());
        let expected_name = temp_dir.path().file_name().unwrap().to_str().unwrap();
        assert_eq!(discovered.repo_name(), expected_name);
    }

    #[test]
    fn discover_from_main_repo_works() {
        let temp_dir = setup_git_repo();
        let config = WorktreeConfig::default();

        let original_cwd = std::env::current_dir().unwrap();
        std::env::set_current_dir(temp_dir.path()).unwrap();

        let manager = NativeWorktreeManager::discover(config).unwrap();

        std::env::set_current_dir(&original_cwd).unwrap();

        assert_eq!(manager.repo_root(), temp_dir.path());
    }

    #[test]
    fn list_worktrees_from_worktree_sees_all() {
        let temp_dir = setup_git_repo();
        let config = WorktreeConfig::default();
        let main_manager =
            NativeWorktreeManager::new(temp_dir.path().to_path_buf(), config.clone()).unwrap();

        // Create worktrees from main
        let (wt1_path, _) = main_manager.create_worktree("session-1", None).unwrap();
        let (wt2_path, _) = main_manager.create_worktree("session-2", None).unwrap();

        let original_cwd = std::env::current_dir().unwrap();

        // Discover from inside session-2
        std::env::set_current_dir(&wt2_path).unwrap();
        let discovered = NativeWorktreeManager::discover(config).unwrap();

        std::env::set_current_dir(&original_cwd).unwrap();

        // Must see all worktrees: main + session-1 + session-2 = 3
        let worktrees = discovered.list_worktrees().unwrap();
        assert_eq!(worktrees.len(), 3);

        // Verify paths include both created worktrees
        let paths: Vec<_> = worktrees.iter().map(|w| &w.path).collect();
        assert!(paths.contains(&&wt1_path));
        assert!(paths.contains(&&wt2_path));
    }

    #[test]
    fn remove_worktree_path_success() {
        let temp_dir = setup_git_repo();
        let config = WorktreeConfig::default();
        let manager = NativeWorktreeManager::new(temp_dir.path().to_path_buf(), config).unwrap();

        let (path, _) = manager.create_worktree("test-session", None).unwrap();
        assert!(path.exists());

        manager.remove_worktree_path(&path).unwrap();
        assert!(!path.exists());
    }

    #[test]
    fn remove_worktree_path_not_found() {
        let temp_dir = setup_git_repo();
        let config = WorktreeConfig::default();
        let manager = NativeWorktreeManager::new(temp_dir.path().to_path_buf(), config).unwrap();

        let result = manager.remove_worktree_path(Path::new("/nonexistent/path"));
        assert!(matches!(
            result,
            Err(WorktreeError::WorktreePathNotFound { .. })
        ));
    }

    #[test]
    fn git_pull_path_worktree_not_found() {
        let temp_dir = setup_git_repo();
        let config = WorktreeConfig::default();
        let manager = NativeWorktreeManager::new(temp_dir.path().to_path_buf(), config).unwrap();

        let result = manager.git_pull_path(Path::new("/nonexistent/path"), PullStrategy::Merge);
        assert!(matches!(
            result,
            Err(WorktreeError::WorktreePathNotFound { .. })
        ));
    }

    #[test]
    fn git_pull_path_no_remote() {
        // Local repo without remote - git pull will fail
        let temp_dir = setup_git_repo();
        let config = WorktreeConfig::default();
        let manager = NativeWorktreeManager::new(temp_dir.path().to_path_buf(), config).unwrap();

        let (path, _) = manager.create_worktree("test-session", None).unwrap();

        // Without a remote, git pull should fail with GitFailed
        let result = manager.git_pull_path(&path, PullStrategy::Merge);
        assert!(matches!(result, Err(WorktreeError::GitFailed(_))));

        // Same for rebase
        let result = manager.git_pull_path(&path, PullStrategy::Rebase);
        assert!(matches!(result, Err(WorktreeError::GitFailed(_))));
    }

    // === Parsing function tests ===

    #[test]
    fn parse_git_status_dirty_empty() {
        assert!(!parse_git_status_dirty(""));
        assert!(!parse_git_status_dirty("   "));
        assert!(!parse_git_status_dirty("\n"));
    }

    #[test]
    fn parse_git_status_dirty_modified() {
        assert!(parse_git_status_dirty(" M file.rs"));
        assert!(parse_git_status_dirty("M  file.rs\n"));
        assert!(parse_git_status_dirty("?? newfile.txt"));
        assert!(parse_git_status_dirty("A  staged.rs\n M modified.rs"));
    }

    #[test]
    fn parse_git_detached_true() {
        assert!(parse_git_detached("HEAD"));
        assert!(parse_git_detached("HEAD\n"));
        assert!(parse_git_detached("  HEAD  "));
    }

    #[test]
    fn parse_git_detached_false() {
        assert!(!parse_git_detached("main"));
        assert!(!parse_git_detached("feature/branch"));
        assert!(!parse_git_detached("jinba/session-123"));
    }

    #[test]
    fn parse_rev_list_count_valid() {
        assert_eq!(parse_rev_list_count("0"), 0);
        assert_eq!(parse_rev_list_count("5"), 5);
        assert_eq!(parse_rev_list_count("123\n"), 123);
        assert_eq!(parse_rev_list_count("  42  "), 42);
    }

    #[test]
    fn parse_rev_list_count_invalid() {
        assert_eq!(parse_rev_list_count(""), 0);
        assert_eq!(parse_rev_list_count("not a number"), 0);
        assert_eq!(parse_rev_list_count("-1"), 0); // u32 cannot be negative
    }

    // === get_status tests ===

    #[test]
    fn get_status_path_not_found() {
        let temp_dir = setup_git_repo();
        let config = WorktreeConfig::default();
        let manager = NativeWorktreeManager::new(temp_dir.path().to_path_buf(), config).unwrap();

        let result = manager.get_status(Path::new("/nonexistent/path"));
        assert!(matches!(
            result,
            Err(WorktreeError::WorktreePathNotFound { .. })
        ));
    }

    #[test]
    fn get_status_clean_worktree() {
        let temp_dir = setup_git_repo();
        let config = WorktreeConfig::default();
        let manager = NativeWorktreeManager::new(temp_dir.path().to_path_buf(), config).unwrap();

        let (path, _) = manager.create_worktree("test-session", None).unwrap();

        let status = manager.get_status(&path).unwrap();
        assert!(!status.dirty);
        assert!(!status.detached);
        // No upstream since local-only repo
        assert!(status.no_upstream);
        assert_eq!(status.ahead, 0);
        assert_eq!(status.behind, 0);
    }

    #[test]
    fn get_status_dirty_worktree() {
        let temp_dir = setup_git_repo();
        let config = WorktreeConfig::default();
        let manager = NativeWorktreeManager::new(temp_dir.path().to_path_buf(), config).unwrap();

        let (path, _) = manager.create_worktree("test-session", None).unwrap();

        // Create a modified file
        std::fs::write(path.join("dirty.txt"), "content").unwrap();

        let status = manager.get_status(&path).unwrap();
        assert!(status.dirty);
    }

    #[test]
    fn get_status_main_repo() {
        let temp_dir = setup_git_repo();
        let config = WorktreeConfig::default();
        let manager = NativeWorktreeManager::new(temp_dir.path().to_path_buf(), config).unwrap();

        let status = manager.get_status(temp_dir.path()).unwrap();
        assert!(!status.dirty);
        assert!(!status.detached);
    }

    // === git_fetch tests ===

    #[test]
    fn git_fetch_path_not_found() {
        let temp_dir = setup_git_repo();
        let config = WorktreeConfig::default();
        let manager = NativeWorktreeManager::new(temp_dir.path().to_path_buf(), config).unwrap();

        let result = manager.git_fetch(Path::new("/nonexistent/path"));
        assert!(matches!(
            result,
            Err(WorktreeError::WorktreePathNotFound { .. })
        ));
    }

    #[test]
    fn git_fetch_no_remote() {
        // Local repo without remote - git fetch --quiet succeeds (no-op)
        let temp_dir = setup_git_repo();
        let config = WorktreeConfig::default();
        let manager = NativeWorktreeManager::new(temp_dir.path().to_path_buf(), config).unwrap();

        let (path, _) = manager.create_worktree("test-session", None).unwrap();

        // git fetch --quiet returns success even without remote (no-op)
        let result = manager.git_fetch(&path);
        assert!(result.is_ok());
    }
}

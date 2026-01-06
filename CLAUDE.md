# CLAUDE.md

This file provides guidance to Claude Code (claude.ai/code) when working with code in this repository.

## Project Requirements

see @requirements.md

## Issue-Driven Development

MUST: Follow the workflow below to proceed with the task.

### Workflow
1. Read issue: `gh issue view <num> --json title,body,comments,labels,state`
2. Plan approach and discuss with user before coding
3. Document plan in issue via `gh issue comment`
4. Create feature branch
5. Implement with progress updates
6. Commit and push
7. Create PR via `gh pr create`

### Progress Updates
Comment on issue via `gh issue comment` after each logical step:
- Keep updates concise (TODO-item sized)
- Include experiment results as command-result pairs
- Wrap verbose output in `<details><summary>` tags

### Commits
- Fetch https://gitmoji.dev/api/gitmojis to select appropriate prefix
- Stage files explicitly (no `git add .`)
- Write clear commit messages
- One logical change per commit (separate concerns)

## CI/CD

### Local Check (CI準拠)

```bash
cargo fmt --check
cargo clippy --all-targets --all-features -- -D warnings
cargo build
cargo test
cargo tarpaulin --skip-clean --fail-under 80
```

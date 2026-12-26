use std::path::{Component, Path, PathBuf};
use std::process::Command;

use crate::{path_from_bytes, walk};

#[derive(Clone, Copy)]
pub struct Scope {
    staged: bool,
    unstaged: bool,
}

pub struct Listed {
    pub path: PathBuf,
    pub inside: PathBuf,
    pub unmerged: bool,
}

impl Scope {
    pub fn new(staged: bool, unstaged: bool) -> Option<Self> {
        (staged || unstaged).then_some(Self { staged, unstaged })
    }

    pub fn flag(self) -> &'static str {
        match (self.staged, self.unstaged) {
            (true, false) => "--staged",
            (false, _) => "--unstaged",
            (true, true) => "--git",
        }
    }

    pub fn list(self, targets: &[PathBuf]) -> Result<Vec<Listed>, String> {
        if targets.is_empty() {
            return self.changed(Path::new(""), None);
        }
        let mut listed = Vec::new();
        for target in targets {
            if walk::metadata(target)?.is_dir() {
                listed.extend(self.changed(target, Some(Path::new(".")))?);
                continue;
            }
            let name = target
                .file_name()
                .ok_or_else(|| format!("not a file: {}", target.display()))?;
            let parent = target.parent().unwrap_or(Path::new(""));
            listed.extend(self.changed(parent, Some(Path::new(name)))?);
        }
        Ok(listed)
    }

    fn changed(self, directory: &Path, only: Option<&Path>) -> Result<Vec<Listed>, String> {
        let prefix = git(directory, &["rev-parse", "--show-prefix"], None)?;
        let prefix = path_from_bytes(prefix.strip_suffix(b"\n").unwrap_or(&prefix))?;
        let untracked = if self.unstaged {
            "--untracked-files=all"
        } else {
            "--untracked-files=no"
        };
        let status = git(
            directory,
            &[
                "status",
                "--porcelain=v1",
                "-z",
                "--no-renames",
                "--ignore-submodules=all",
                untracked,
            ],
            only,
        )?;
        let mut listed = Vec::new();
        for entry in status.split(|byte| *byte == 0) {
            let [index, worktree, b' ', name @ ..] = entry else {
                continue;
            };
            let unmerged = matches!(
                (index, worktree),
                (b'U', _) | (_, b'U') | (b'A', b'A') | (b'D', b'D')
            );
            if !unmerged && !self.covers(*index, *worktree) {
                continue;
            }
            let name = path_from_bytes(name)?;
            let inside = match only {
                Some(_) => name.strip_prefix(&prefix).unwrap_or(&name).to_path_buf(),
                None => name.clone(),
            };
            listed.push(Listed {
                path: locate(directory, &prefix, &name),
                inside,
                unmerged,
            });
        }
        Ok(listed)
    }

    fn covers(self, index: u8, worktree: u8) -> bool {
        self.staged && matches!(index, b'M' | b'A' | b'T')
            || self.unstaged && matches!(worktree, b'M' | b'A' | b'T' | b'?')
    }
}

fn locate(directory: &Path, prefix: &Path, name: &Path) -> PathBuf {
    if let Ok(rest) = name.strip_prefix(prefix) {
        return directory.join(rest);
    }
    let mut located = directory.to_path_buf();
    located.extend(prefix.components().map(|_| Component::ParentDir));
    located.join(name)
}

fn git(directory: &Path, arguments: &[&str], only: Option<&Path>) -> Result<Vec<u8>, String> {
    let mut command = Command::new("git");
    command
        .args(["--no-optional-locks", "--literal-pathspecs"])
        .args(arguments);
    if let Some(only) = only {
        command.arg("--").arg(only);
    }
    if !directory.as_os_str().is_empty() {
        command.current_dir(directory);
    }
    let output = command.output().map_err(|error| format!("git: {error}"))?;
    if output.status.success() {
        return Ok(output.stdout);
    }
    let message = String::from_utf8_lossy(&output.stderr);
    let message = message.trim();
    Err(format!(
        "git: {}",
        message.strip_prefix("fatal: ").unwrap_or(message)
    ))
}

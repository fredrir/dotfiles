use std::path::{Path, PathBuf};
use std::process::Command;

use crate::message;

pub struct Repo {
    pub(crate) git: gix::Repository,
    root: PathBuf,
}

impl Repo {
    pub fn here() -> Result<Repo, String> {
        let mut git = match gix::discover(".") {
            Ok(git) => git,
            Err(gix::discover::Error::Discover(_)) => return Err("not a git repository".into()),
            Err(error) => return Err(message(error)),
        };
        git.object_cache_size_if_unset(8 * 1024 * 1024);
        let root = git
            .workdir()
            .ok_or("a bare repository has no working tree")?;
        let root = gix::path::realpath(root).map_err(message)?;
        Ok(Repo { git, root })
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn index_matches_head(&self) -> Result<bool, String> {
        let head = self.git.head_tree_id_or_empty().map_err(message)?.detach();
        let index = self.git.index_or_empty().map_err(message)?;
        if let Some(cached) = index.tree()
            && cached.num_entries.is_some()
        {
            return Ok(cached.id == head);
        }
        let mut same = true;
        self.git
            .tree_index_status(
                &head,
                &index,
                None,
                gix::status::tree_index::TrackRenames::Disabled,
                |_, _, _| {
                    same = false;
                    Ok::<_, std::convert::Infallible>(std::ops::ControlFlow::Break(()))
                },
            )
            .map_err(message)?;
        Ok(same)
    }
}

pub fn git(arguments: &[&str]) -> Result<i32, String> {
    let status = Command::new("git")
        .args(arguments)
        .status()
        .map_err(|error| format!("git {}: {error}", arguments[0]))?;
    Ok(status.code().unwrap_or(1))
}

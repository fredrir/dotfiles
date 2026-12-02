use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

use dotfmt_core::config::Resolver;
use dotfmt_core::diagnostic::{Diagnostic, DiagnosticKind};
use ignore::{DirEntry, WalkBuilder, WalkState};
use workstation::walk::SKIP;
pub use workstation::walk::Symlinks;

pub use super::ignore::Ignores;

#[derive(Debug)]
pub struct Gathered {
    pub files: Vec<PathBuf>,
    pub unreadable: usize,
}

pub fn gather(
    target: &Path,
    symlinks: Symlinks,
    ignores: &Ignores,
    accepts: impl Fn(&Path) -> bool + Sync,
) -> Result<Gathered, Diagnostic> {
    let found = fs::metadata(target).map_err(|error| {
        Diagnostic::new(DiagnosticKind::Io, error.to_string()).with_path(target)
    })?;
    if !found.is_dir() {
        if !found.is_file() {
            return Err(
                Diagnostic::new(DiagnosticKind::Io, "not a regular file or directory")
                    .with_path(target),
            );
        }
        return Ok(Gathered {
            files: vec![target.to_path_buf()],
            unreadable: 0,
        });
    }
    if ignores.ignored(target, true) {
        return Ok(Gathered {
            files: Vec::new(),
            unreadable: 0,
        });
    }

    let files = Mutex::new(Vec::new());
    let unreadable = AtomicUsize::new(0);
    let root = target.to_path_buf();
    let base = fs::canonicalize(target).unwrap_or_else(|_| root.clone());
    let filter = ignores.clone();
    WalkBuilder::new(target)
        .standard_filters(false)
        .threads(rayon::current_num_threads())
        .filter_entry(move |entry| admitted(entry, &filter, &root, &base))
        .build_parallel()
        .run(|| {
            Box::new(|walked| {
                match walked {
                    Ok(entry) if entry.depth() > 0 && wanted(&entry, symlinks) => {
                        if accepts(entry.path()) {
                            files
                                .lock()
                                .unwrap_or_else(|poisoned| poisoned.into_inner())
                                .push(entry.into_path());
                        }
                    }
                    Ok(_) => {}
                    Err(_) => {
                        unreadable.fetch_add(1, Ordering::Relaxed);
                    }
                }
                WalkState::Continue
            })
        });
    let mut files = files
        .into_inner()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    files.sort();
    Ok(Gathered {
        files,
        unreadable: unreadable.into_inner(),
    })
}

fn admitted(entry: &DirEntry, ignores: &Ignores, root: &Path, base: &Path) -> bool {
    let is_dir = entry.file_type().is_some_and(|kind| kind.is_dir());
    if is_dir
        && SKIP
            .iter()
            .any(|skip| entry.file_name() == OsStr::new(skip))
    {
        return false;
    }
    if !ignores.enabled() {
        return true;
    }
    let relative = entry.path().strip_prefix(root).unwrap_or(entry.path());
    !ignores.matched(&base.join(relative), is_dir)
}

fn wanted(entry: &DirEntry, symlinks: Symlinks) -> bool {
    entry
        .file_type()
        .is_some_and(|kind| kind.is_file() || (kind.is_symlink() && symlinks == Symlinks::Report))
}

pub(super) struct Candidate {
    pub path: PathBuf,
    pub absolute: PathBuf,
    pub explicit: bool,
}

#[derive(Default)]
pub(super) struct Discovered {
    pub candidates: Vec<Candidate>,
    pub directories: Vec<PathBuf>,
    pub diagnostics: Vec<Diagnostic>,
    pub unreadable: usize,
}

pub(super) fn discover(targets: &[PathBuf], resolver: &Resolver, ignores: &Ignores) -> Discovered {
    let mut result = Discovered::default();
    let mut normalized = Vec::new();
    for target in targets {
        match resolver.absolute_path(target) {
            Ok(absolute) => normalized.push((target, absolute)),
            Err(error) => result.diagnostics.push(error),
        }
    }
    normalized.sort_by_key(|(_, absolute)| absolute.components().count());
    let mut roots = Vec::new();
    for (target, absolute) in normalized {
        let is_dir = absolute.is_dir();
        if is_dir
            && roots
                .iter()
                .any(|root: &PathBuf| directory_covered(root, &absolute))
        {
            continue;
        }
        if is_dir {
            result.directories.push(target.clone());
        }
        match gather(&absolute, Symlinks::Report, ignores, |_| true) {
            Ok(found) => {
                if is_dir && found.unreadable == 0 {
                    roots.push(absolute.clone());
                }
                result.unreadable += found.unreadable;
                for path in found.files {
                    let shown = if is_dir {
                        target.join(path.strip_prefix(&absolute).unwrap_or(&path))
                    } else {
                        target.clone()
                    };
                    result.candidates.push(Candidate {
                        path: shown,
                        absolute: path,
                        explicit: !is_dir,
                    });
                }
            }
            Err(mut error) => {
                error.path = Some(target.clone());
                result.diagnostics.push(error);
            }
        }
    }
    result.candidates.sort_by(|left, right| {
        left.path
            .cmp(&right.path)
            .then_with(|| right.explicit.cmp(&left.explicit))
    });
    result
}

fn directory_covered(root: &Path, target: &Path) -> bool {
    if !target.starts_with(root) {
        return false;
    }
    target
        .ancestors()
        .take_while(|path| *path != root)
        .all(|path| {
            !path
                .file_name()
                .is_some_and(|name| SKIP.iter().any(|skip| name == *skip))
                && fs::symlink_metadata(path).is_ok_and(|metadata| metadata.is_dir())
        })
}

#[cfg(test)]
#[path = "../../tests/app/discovery.rs"]
mod tests;

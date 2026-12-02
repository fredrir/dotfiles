use std::fs;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, Default)]
pub struct Spelling(Vec<(PathBuf, PathBuf)>);

impl Spelling {
    pub fn of(spelled: &Path) -> Self {
        let mut pairs = Vec::new();
        for ancestor in spelled
            .ancestors()
            .filter(|ancestor| !ancestor.as_os_str().is_empty())
        {
            let Ok(canonical) = fs::canonicalize(ancestor) else {
                continue;
            };
            if canonical == ancestor {
                break;
            }
            pairs.push((canonical, ancestor.to_path_buf()));
        }
        Self(pairs)
    }

    pub fn apply(&self, path: &Path) -> PathBuf {
        self.0
            .iter()
            .find_map(|(canonical, spelled)| rebase(path, canonical, spelled))
            .unwrap_or_else(|| path.to_path_buf())
    }
}

pub fn rebase(path: &Path, from: &Path, to: &Path) -> Option<PathBuf> {
    let rest = path.strip_prefix(from).ok()?;
    Some(if rest.as_os_str().is_empty() {
        to.to_path_buf()
    } else {
        to.join(rest)
    })
}

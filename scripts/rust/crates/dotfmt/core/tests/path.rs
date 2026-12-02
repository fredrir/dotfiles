#![forbid(unsafe_code)]

use std::fs;
use std::path::Path;

use dotfmt_core::path::{Spelling, rebase};

#[cfg(unix)]
#[test]
fn canonical_paths_take_the_spelling_of_the_nearest_spelled_ancestor() {
    let root = tempfile::tempdir().unwrap();
    fs::create_dir_all(root.path().join("real/app")).unwrap();
    fs::write(root.path().join("real/app/page.tsx"), "").unwrap();
    fs::write(root.path().join("real/globals.css"), "").unwrap();
    std::os::unix::fs::symlink(root.path().join("real"), root.path().join("link")).unwrap();
    let spelling = Spelling::of(&root.path().join("link/app/page.tsx"));

    let stylesheet = fs::canonicalize(root.path().join("real/globals.css")).unwrap();
    assert_eq!(
        spelling.apply(&stylesheet),
        root.path().join("link/globals.css")
    );
    let package = fs::canonicalize(root.path().join("real")).unwrap();
    assert_eq!(spelling.apply(&package), root.path().join("link"));
    assert_eq!(
        spelling.apply(Path::new("/elsewhere/a.css")),
        Path::new("/elsewhere/a.css")
    );
}

#[test]
fn rebase_swaps_only_whole_component_prefixes() {
    assert_eq!(
        rebase(
            Path::new("/private/var/a"),
            Path::new("/private/var"),
            Path::new("/var")
        ),
        Some(Path::new("/var/a").to_path_buf())
    );
    assert_eq!(
        rebase(
            Path::new("/private/var"),
            Path::new("/private/var"),
            Path::new("/var")
        ),
        Some(Path::new("/var").to_path_buf())
    );
    assert_eq!(
        rebase(
            Path::new("/private/variant"),
            Path::new("/private/var"),
            Path::new("/var")
        ),
        None
    );
}

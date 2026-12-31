use super::*;
use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::PermissionsExt;

type Shape = (String, RowKind, bool, u64, u64);

type Answer = (u64, u64, usize, usize, Vec<Shape>);

fn shape(walked: Walked) -> Answer {
    let mut rows: Vec<Shape> = walked
        .rows
        .into_iter()
        .map(|row| {
            (
                row.name,
                row.kind,
                row.executable,
                row.measure.bytes,
                row.measure.lines,
            )
        })
        .collect();
    rows.sort();
    (
        walked.measure.bytes,
        walked.measure.lines,
        walked.measure.unreadable,
        walked.measure.dataless,
        rows,
    )
}

fn fixture() -> tempfile::TempDir {
    let root = tempfile::tempdir().unwrap();
    let at = |path: &str| root.path().join(path);
    fs::create_dir_all(at("visible/deeper")).unwrap();
    fs::create_dir_all(at(".hidden/deeper")).unwrap();
    fs::write(at("notes.txt"), "one\ntwo\nthree\n").unwrap();
    fs::write(at("no-newline.txt"), "trailing").unwrap();
    fs::write(at("binary.bin"), b"\0\0\n\n\n").unwrap();
    fs::write(at(".secret"), "hidden\n").unwrap();
    fs::write(at("visible/inner.txt"), "a\nb\n").unwrap();
    fs::write(at("visible/deeper/deep.txt"), "deep\n").unwrap();
    fs::write(at(".hidden/deeper/buried.txt"), "buried\n").unwrap();
    fs::write(at("spaced name.txt"), "space\n").unwrap();
    fs::write(at("ünicode.txt"), "unicode\n").unwrap();
    let runnable = at("run.sh");
    fs::write(&runnable, "#!/bin/sh\n").unwrap();
    let mut mode = fs::metadata(&runnable).unwrap().permissions();
    mode.set_mode(0o755);
    fs::set_permissions(&runnable, mode).unwrap();
    fs::hard_link(at("notes.txt"), at("visible/same-file.txt")).unwrap();
    std::os::unix::fs::symlink("notes.txt", at("link")).unwrap();
    std::os::unix::fs::symlink("/nowhere", at("broken")).unwrap();
    std::os::unix::fs::symlink("visible", at("dirlink")).unwrap();
    root
}

#[test]
fn the_bulk_walk_agrees_with_the_portable_one() {
    let root = fixture();
    for lines in [false, true] {
        for all in [false, true] {
            for apparent in [false, true] {
                for display_depth in [0, 1, 2, usize::MAX] {
                    let options = Options {
                        lines,
                        all,
                        apparent,
                        display_depth,
                        ..Options::default()
                    };
                    let bulk = shape(walk_parity(&options, root.path()).expect("bulk walk runs"));
                    let portable = shape(portable_walk::walk_directory(&options, root.path()));
                    assert_eq!(
                        bulk, portable,
                        "lines={lines} all={all} apparent={apparent} depth={display_depth}"
                    );

                    // Also verify production bulk::walk agrees on the active display metric.
                    let prod = walk(&options, root.path()).expect("production bulk walk runs");
                    if lines {
                        assert_eq!(prod.measure.lines, portable.1);
                    } else {
                        assert_eq!(prod.measure.bytes, portable.0);
                    }
                    assert_eq!(prod.measure.unreadable, portable.2);
                    assert_eq!(prod.measure.dataless, portable.3);
                    assert_eq!(prod.rows.len(), portable.4.len());
                }
            }
        }
    }
}

#[test]
fn ignored_entries_never_reach_the_totals() {
    let root = fixture();
    let plain = Options {
        display_depth: 1,
        ..Options::default()
    };
    let whole = walk_parity(&plain, root.path()).expect("bulk walk runs");
    let options = Options {
        display_depth: 1,
        ignore: crate::ignore::Ignore::new(&["visible".to_string()]),
        ..Options::default()
    };
    let trimmed = walk_parity(&options, root.path()).expect("bulk walk runs");
    assert!(trimmed.measure.bytes < whole.measure.bytes);
    assert!(!trimmed.rows.iter().any(|row| row.name == "visible"));
    let portable = portable_walk::walk_directory(&options, root.path());
    assert_eq!(trimmed.measure.bytes, portable.measure.bytes);
}

#[test]
fn one_file_system_agrees_with_the_portable_walk() {
    let root = fixture();
    let here = portable_walk::device(&fs::symlink_metadata(root.path()).unwrap());
    for device in [Some(here), Some(here.wrapping_add(1)), None] {
        let options = Options {
            display_depth: usize::MAX,
            device,
            ..Options::default()
        };
        let bulk = shape(walk_parity(&options, root.path()).expect("bulk walk runs"));
        let portable = shape(portable_walk::walk_directory(&options, root.path()));
        assert_eq!(bulk, portable, "device={device:?}");
    }
    let elsewhere = Options {
        display_depth: usize::MAX,
        device: Some(here.wrapping_add(1)),
        ..Options::default()
    };
    let walked = walk_parity(&elsewhere, root.path()).expect("bulk walk runs");
    assert_eq!(walked.measure.bytes, 0);
    assert!(walked.rows.is_empty());
}

#[test]
fn directory_symlinks_are_not_followed() {
    let root = fixture();
    let options = Options {
        lines: false,
        all: false,
        display_depth: usize::MAX,
        ..Options::default()
    };
    let walked = walk_parity(&options, root.path()).expect("bulk walk runs");
    let rows = &walked.rows;
    let dirlink = rows.iter().find(|row| row.name == "dirlink").unwrap();
    assert_eq!(dirlink.kind, RowKind::Link);
    assert!(!rows.iter().any(|row| row.name.starts_with("dirlink/")));
}

#[test]
fn hardlink_dedupe_in_lines_mode_matches_portable_and_is_deterministic() {
    let root = tempfile::tempdir().unwrap();
    fs::create_dir(root.path().join("apples")).unwrap();
    fs::create_dir(root.path().join("bananas")).unwrap();
    fs::write(root.path().join("apples/one.txt"), "a\nb\nc\n").unwrap();
    fs::hard_link(
        root.path().join("apples/one.txt"),
        root.path().join("bananas/two.txt"),
    )
    .unwrap();

    let options = Options {
        lines: true,
        apparent: true,
        display_depth: usize::MAX,
        ..Options::default()
    };
    for _ in 0..8 {
        let bulk = shape(walk_parity(&options, root.path()).expect("bulk walk runs"));
        let portable = shape(portable_walk::walk_directory(&options, root.path()));
        assert_eq!(bulk, portable);
        assert_eq!(bulk.1, 3);
        let lines_of = |name: &str| {
            bulk.4
                .iter()
                .find(|row| row.0 == name)
                .unwrap_or_else(|| panic!("missing row {name}"))
                .4
        };
        assert_eq!(lines_of("apples/one.txt"), 3);
        assert_eq!(lines_of("apples"), 3);
        assert_eq!(lines_of("bananas/two.txt"), 0);
        assert_eq!(lines_of("bananas"), 0);
    }
}

#[test]
fn wide_and_deep_trees_never_exhaust_fds() {
    let root = tempfile::tempdir().unwrap();
    // Create > MAX_DIR_FDS sibling directories to exercise RelPath budget overflow.
    for i in 0..90 {
        let dir = root.path().join(format!("wide_{i:03}"));
        fs::create_dir(&dir).unwrap();
        fs::write(dir.join("f.txt"), "hello\n").unwrap();
    }
    // Create a deeply nested chain (120 levels deep) to exercise tail-call / segment walk.
    let mut deep = root.path().join("deep");
    fs::create_dir(&deep).unwrap();
    for i in 0..120 {
        deep = deep.join(format!("d{i}"));
        fs::create_dir(&deep).unwrap();
    }
    fs::write(deep.join("leaf.txt"), "1\n2\n3\n4\n").unwrap();

    let options = Options {
        lines: true,
        apparent: true,
        display_depth: usize::MAX,
        ..Options::default()
    };
    let bulk = shape(walk_parity(&options, root.path()).expect("bulk walk runs"));
    let portable = shape(portable_walk::walk_directory(&options, root.path()));
    assert_eq!(bulk, portable);
    assert_eq!(bulk.1, 90 + 4);
    assert_eq!(bulk.2, 0);
}

#[test]
fn large_file_chunked_line_counting_matches_portable() {
    let root = tempfile::tempdir().unwrap();
    // 5 MiB text file (> LARGE_FILE_THRESHOLD) + 5 MiB binary file.
    let line = b"0123456789abcdef0123456789abcdef\n";
    let count = (5 * 1024 * 1024) / line.len();
    let mut text = Vec::with_capacity(count * line.len());
    for _ in 0..count {
        text.extend_from_slice(line);
    }
    fs::write(root.path().join("big.txt"), &text).unwrap();

    let mut bin = vec![b'\n'; 5 * 1024 * 1024];
    bin[200 * 1024] = 0; // NUL inside first 256 KiB
    fs::write(root.path().join("big.bin"), &bin).unwrap();

    let options = Options {
        lines: true,
        apparent: true,
        display_depth: 1,
        ..Options::default()
    };
    let bulk = shape(walk_parity(&options, root.path()).expect("bulk walk runs"));
    let portable = shape(portable_walk::walk_directory(&options, root.path()));
    assert_eq!(bulk, portable);
    assert_eq!(bulk.1, count as u64);

    // Stress production bulk::walk with multiple parallel large files to ensure race-free chunk completion.
    for i in 0..4 {
        fs::write(root.path().join(format!("big_{i}.txt")), &text).unwrap();
    }
    let prod = walk(&options, root.path()).expect("production bulk walk runs");
    assert_eq!(prod.measure.lines, (count as u64) * 5);
    assert_eq!(prod.measure.unreadable, 0);
}

#[test]
fn unreadable_entries_agree_between_bulk_and_portable() {
    let root = tempfile::tempdir().unwrap();
    let locked_dir = root.path().join("locked_dir");
    fs::create_dir(&locked_dir).unwrap();
    fs::write(locked_dir.join("inside.txt"), "secret\n").unwrap();
    let locked_file = root.path().join("locked.txt");
    fs::write(&locked_file, "cantread\n").unwrap();
    fs::write(root.path().join("ok.txt"), "a\nb\n").unwrap();

    fs::set_permissions(&locked_dir, fs::Permissions::from_mode(0o000)).unwrap();
    fs::set_permissions(&locked_file, fs::Permissions::from_mode(0o000)).unwrap();

    let options = Options {
        lines: true,
        apparent: true,
        display_depth: 1,
        ..Options::default()
    };
    let bulk = shape(walk_parity(&options, root.path()).expect("bulk walk runs"));
    let portable = shape(portable_walk::walk_directory(&options, root.path()));

    // Restore perms so tempdir cleans up reliably even if assertions fail.
    let _ = fs::set_permissions(&locked_dir, fs::Permissions::from_mode(0o755));
    let _ = fs::set_permissions(&locked_file, fs::Permissions::from_mode(0o644));

    assert_eq!(bulk, portable);
    assert_eq!(bulk.1, 2);
    assert_eq!(bulk.2, 2);
}

#[test]
fn non_utf8_colliding_dirs_never_underflow_dedupe() {
    let root = tempfile::tempdir().unwrap();
    // On APFS, filenames must be valid UTF-8, so skip gracefully if the filesystem rejects raw bytes.
    let dir_a = root.path().join(OsStr::from_bytes(b"d\xfe"));
    let dir_b = root.path().join(OsStr::from_bytes(b"d\xff"));
    if fs::create_dir(&dir_a).is_err() || fs::create_dir(&dir_b).is_err() {
        return;
    }
    fs::write(root.path().join("a1"), "hello\n").unwrap();
    fs::write(root.path().join("a2"), "world\n").unwrap();
    fs::hard_link(root.path().join("a1"), dir_a.join("h")).unwrap();
    fs::hard_link(root.path().join("a2"), dir_b.join("h")).unwrap();

    let options = Options {
        lines: true,
        apparent: true,
        display_depth: usize::MAX,
        ..Options::default()
    };
    let bulk = shape(walk_parity(&options, root.path()).expect("bulk walk runs"));
    let portable = shape(portable_walk::walk_directory(&options, root.path()));
    assert_eq!(bulk, portable);
    assert_eq!(bulk.0, 12);
    assert_eq!(bulk.1, 2);
}

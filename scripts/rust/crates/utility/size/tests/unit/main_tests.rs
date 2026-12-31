use super::*;
use crate::format::{
    Palette, basename, grouped, human_size, icon_for, sanitize_display, write_table,
};
use crate::ignore::{Ignore, matches};
use crate::tree::{Row, RowKind};
use crate::walk::allocated;
use std::fs;

fn tree() -> tempfile::TempDir {
    let root = tempfile::tempdir().unwrap();
    fs::write(root.path().join("notes.txt"), "one\ntwo\nthree\n").unwrap();
    fs::write(root.path().join(".secret"), "hidden\n").unwrap();
    fs::create_dir(root.path().join("assets")).unwrap();
    fs::write(root.path().join("assets/a.bin"), vec![0u8; 2500]).unwrap();
    fs::create_dir(root.path().join(".cache")).unwrap();
    fs::write(root.path().join(".cache/blob"), vec![0u8; 100]).unwrap();
    root
}

fn logical() -> Options {
    Options {
        apparent: true,
        ..Options::default()
    }
}

fn walk_all(root: &Path, lines: bool, all: bool, depth: usize) -> (Vec<Row>, Measure) {
    let options = Options {
        lines,
        all,
        display_depth: depth,
        ..logical()
    };
    let Walked { measure, mut rows } = walk_directory(&options, root);
    sort_rows(&mut rows, lines);
    (rows, measure)
}

#[test]
fn totals_include_hidden_files_rows_do_not() {
    let root = tree();
    let (rows, total) = walk_all(root.path(), false, false, 1);
    assert_eq!(total.bytes, 14 + 7 + 2500 + 100);
    let names: Vec<&str> = rows.iter().map(|row| row.name.as_str()).collect();
    assert_eq!(names, vec!["notes.txt", "assets"]);
    let assets = rows.iter().find(|row| row.name == "assets").unwrap();
    assert_eq!(assets.measure.bytes, 2500);
}

#[test]
fn a_sparse_file_measures_what_it_holds() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("image.raw");
    let claimed = 64 * 1024 * 1024;
    fs::File::create(&path).unwrap().set_len(claimed).unwrap();
    let metadata = fs::symlink_metadata(&path).unwrap();

    assert_eq!(
        measure_file_target(&path, &metadata, &logical()).bytes,
        claimed
    );
    let on_disk = measure_file_target(&path, &metadata, &Options::default()).bytes;
    assert!(
        on_disk < claimed,
        "{on_disk} blocks for a hole of {claimed}"
    );
}

#[test]
fn disk_mode_counts_every_entry_the_tree_holds() {
    fn by_hand(directory: &Path) -> u64 {
        fs::read_dir(directory)
            .unwrap()
            .flatten()
            .map(|entry| {
                let metadata = entry.metadata().unwrap();
                let below = if metadata.is_dir() {
                    by_hand(&entry.path())
                } else {
                    0
                };
                allocated(&metadata) + below
            })
            .sum()
    }

    let root = tree();
    let options = Options {
        display_depth: usize::MAX,
        ..Options::default()
    };
    let walked = walk_directory(&options, root.path());
    assert_eq!(walked.measure.bytes, by_hand(root.path()));
}

#[test]
fn one_file_system_keeps_the_targets_device_and_drops_the_rest() {
    let root = tree();
    let here = device(&fs::symlink_metadata(root.path()).unwrap());
    let walk_dev = |dev| {
        let options = Options {
            display_depth: usize::MAX,
            device: dev,
            ..logical()
        };
        let walked = walk_directory(&options, root.path());
        (walked.measure.bytes, walked.rows.len())
    };

    assert_eq!(walk_dev(Some(here)), walk_dev(None));
    assert_eq!(walk_dev(Some(here.wrapping_add(1))), (0, 0));
}

#[test]
fn all_reveals_hidden_entries() {
    let root = tree();
    let (rows, _) = walk_all(root.path(), false, true, 1);
    assert!(rows.iter().any(|row| row.name == ".secret"));
    assert!(rows.iter().any(|row| row.name == ".cache"));
}

#[test]
fn depth_limits_the_listing_not_the_totals() {
    let root = tree();
    let (shallow, total) = walk_all(root.path(), false, false, 1);
    assert!(!shallow.iter().any(|row| row.name.contains("a.bin")));
    let (deep, deep_total) = walk_all(root.path(), false, false, usize::MAX);
    assert!(
        deep.iter()
            .any(|row| row.name == Path::new("assets").join("a.bin").to_string_lossy())
    );
    assert!(!deep.iter().any(|row| row.name.contains("blob")));
    assert_eq!(total.bytes, deep_total.bytes);
}

#[test]
fn line_mode_counts_newlines_recursively() {
    let root = tree();
    let (rows, total) = walk_all(root.path(), true, false, 1);
    assert_eq!(total.lines, 3 + 1);
    let notes = rows.iter().find(|row| row.name == "notes.txt").unwrap();
    assert_eq!(notes.measure.lines, 3);
}

#[test]
fn binary_files_count_zero_lines() {
    let root = tree();
    let mut noise = vec![0u8; 64];
    noise.extend_from_slice(b"\n\n\n");
    fs::write(root.path().join("blob.bin"), noise).unwrap();
    let (rows, _) = walk_all(root.path(), true, false, 1);
    let blob = rows.iter().find(|row| row.name == "blob.bin").unwrap();
    assert_eq!(blob.measure.lines, 0);
}

#[test]
fn binary_nul_detected_across_short_reads() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("late-nul.bin");
    let mut data = vec![b'\n'; 128 * 1024];
    data[100 * 1024] = 0;
    fs::write(&path, &data).unwrap();
    let mut file = fs::File::open(&path).unwrap();
    // Tiny 4 KiB buffer forces many reads while still scanning up to 256 KiB for NUL.
    let mut small_buf = vec![0u8; 4096];
    let lines =
        crate::lines::count_lines_in_with_buf(&mut file, Some(data.len() as u64), &mut small_buf);
    assert_eq!(lines, Some(0));
}

#[test]
fn line_mode_sorts_by_lines() {
    let root = tree();
    fs::write(root.path().join("tiny.txt"), "a\nb\nc\nd\ne\n").unwrap();
    let (rows, _) = walk_all(root.path(), true, false, 1);
    assert_eq!(rows.last().unwrap().name, "tiny.txt");
}

#[test]
fn rows_sort_smallest_first_whatever_their_kind() {
    let root = tree();
    fs::write(root.path().join("big.txt"), vec![b'x'; 9000]).unwrap();
    let (rows, _) = walk_all(root.path(), false, false, 1);
    let names: Vec<&str> = rows.iter().map(|row| row.name.as_str()).collect();
    assert_eq!(names, vec!["notes.txt", "assets", "big.txt"]);
}

#[test]
fn human_sizes_match_the_house_style_and_roll_over_cleanly() {
    assert_eq!(human_size(0), "0 B");
    assert_eq!(human_size(999), "999 B");
    assert_eq!(human_size(1_000), "1.0 kB");
    assert_eq!(human_size(1_400), "1.4 kB");
    assert_eq!(human_size(3_000), "3.0 kB");
    assert_eq!(human_size(9_949), "9.9 kB");
    assert_eq!(human_size(9_950), "10 kB");
    assert_eq!(human_size(999_499), "999 kB");
    assert_eq!(human_size(999_500), "1.0 MB");
    assert_eq!(human_size(999_999), "1.0 MB");
    assert_eq!(human_size(31_000_000), "31 MB");
    assert_eq!(human_size(45_300_000), "45 MB");
    assert_eq!(human_size(1_000_000_000_000_000_000), "1.0 EB");
    assert_eq!(human_size(u64::MAX), "18 EB");
}

#[test]
fn unique_prefix_resolves_and_respects_trailing_slash_and_hidden() {
    let root = tree();
    let target = root.path().join("note");
    assert_eq!(resolve(target).unwrap(), root.path().join("notes.txt"));
    assert!(resolve(root.path().join("nothing")).is_err());

    // Trailing slash only matches directories, not files like notes.txt.
    assert!(resolve(root.path().join("note/")).is_err());
    assert_eq!(
        resolve(root.path().join("ass/")).unwrap(),
        root.path().join("assets")
    );

    // Hidden files are only matched when the typed prefix starts with '.'.
    assert!(resolve(root.path().join("sec")).is_err());
    assert_eq!(
        resolve(root.path().join(".sec")).unwrap(),
        root.path().join(".secret")
    );
}

#[cfg(unix)]
#[test]
fn resolve_target_follows_root_symlinks_and_keeps_broken_symlinks() {
    let root = tree();
    let dir_link = root.path().join("assets-link");
    std::os::unix::fs::symlink(root.path().join("assets"), &dir_link).unwrap();
    let (_, meta) = resolve_target(dir_link).unwrap();
    assert!(meta.is_dir());

    let broken = root.path().join("broken");
    std::os::unix::fs::symlink("/definitely-nowhere-12345", &broken).unwrap();
    let (resolved, sym_meta) = resolve_target(broken.clone()).unwrap();
    assert_eq!(resolved, broken);
    assert!(sym_meta.file_type().is_symlink());
}

#[test]
fn grouped_thousands() {
    assert_eq!(grouped(0), "0");
    assert_eq!(grouped(58), "58");
    assert_eq!(grouped(12345), "12,345");
    assert_eq!(grouped(1_000_000), "1,000,000");
}

fn row(name: &str, kind: RowKind) -> Row {
    Row {
        name: name.to_string(),
        kind,
        executable: false,
        measure: Measure::default(),
    }
}

#[test]
fn the_palette_reads_the_themes_entries() {
    let palette = Palette::parse("reset:fi=38;2;186:di=38;2;61:ex=38;2;124:ln=38;2;26");
    assert_eq!(
        palette.color(&row("src", RowKind::Directory), "src"),
        Some("38;2;61")
    );
    assert_eq!(
        palette.color(&row("link", RowKind::Link), "link"),
        Some("38;2;26")
    );
    assert_eq!(
        palette.color(&row("notes.txt", RowKind::File), "notes.txt"),
        Some("38;2;186")
    );
    let mut runnable = row("build.sh", RowKind::File);
    runnable.executable = true;
    assert_eq!(palette.color(&runnable, "build.sh"), Some("38;2;124"));
}

#[test]
fn an_empty_table_falls_back_to_the_gnu_defaults() {
    let palette = Palette::parse("");
    assert_eq!(
        palette.color(&row("src", RowKind::Directory), "src"),
        Some("01;34")
    );
    assert_eq!(
        palette.color(&row("notes.txt", RowKind::File), "notes.txt"),
        None
    );
}

#[test]
fn a_longer_key_is_not_mistaken_for_a_shorter_one() {
    let palette = Palette::parse("dirty=1:link=2");
    assert_eq!(
        palette.color(&row("src", RowKind::Directory), "src"),
        Some("01;34")
    );
    assert_eq!(palette.color(&row("l", RowKind::Link), "l"), Some("01;36"));
}

#[test]
fn eza_colors_overlay_ls_colors_and_support_colon_sgr_and_multi_dot_extensions() {
    let palette = Palette::from_tables(
        Some("*.rs=38:2:200:100:50:*.gz=31:ln=target"),
        Some("*.tar.gz=38:2:10:20:30:*.txt=01;35"),
    );
    assert_eq!(
        palette.color(&row("main.rs", RowKind::File), "main.rs"),
        Some("38:2:200:100:50")
    );
    assert_eq!(
        palette.color(&row("a.txt", RowKind::File), "a.txt"),
        Some("01;35")
    );
    assert_eq!(
        palette.color(&row("pkg.tar.gz", RowKind::File), "pkg.tar.gz"),
        Some("38:2:10:20:30")
    );
    assert_eq!(
        palette.color(&row("solo.gz", RowKind::File), "solo.gz"),
        Some("31")
    );
    // ln=target keeps default link color rather than uncoloring.
    assert_eq!(
        palette.color(&row("sym", RowKind::Link), "sym"),
        Some("01;36")
    );

    // Explicit empty values clear inherited defaults and LS_COLORS extensions.
    let cleared = Palette::from_tables(Some("*.txt=01;34"), Some("di=:*.txt="));
    assert_eq!(cleared.color(&row("src", RowKind::Directory), "src"), None);
    assert_eq!(cleared.color(&row("a.txt", RowKind::File), "a.txt"), None);
}

fn linked() -> tempfile::TempDir {
    let root = tempfile::tempdir().unwrap();
    fs::create_dir(root.path().join("apples")).unwrap();
    fs::create_dir(root.path().join("bananas")).unwrap();
    fs::write(root.path().join("apples/one.txt"), "hello\n").unwrap();
    fs::hard_link(
        root.path().join("apples/one.txt"),
        root.path().join("bananas/two.txt"),
    )
    .unwrap();
    fs::write(root.path().join("solo.txt"), "abc").unwrap();
    root
}

fn walk_and_dedupe(options: &Options, root: &Path) -> (Measure, Vec<Row>) {
    let Walked { measure, rows } = walk_directory(options, root);
    (measure, rows)
}

#[test]
fn a_file_with_two_names_counts_once() {
    let root = linked();
    let options = Options {
        display_depth: usize::MAX,
        ..logical()
    };
    let (total, _) = walk_and_dedupe(&options, root.path());
    assert_eq!(total.bytes, 6 + 3);
}

#[test]
fn the_lowest_path_is_the_one_that_counts() {
    let root = linked();
    let options = Options {
        display_depth: usize::MAX,
        ..logical()
    };
    for _ in 0..8 {
        let (_, rows) = walk_and_dedupe(&options, root.path());
        let bytes = |name: &str| {
            rows.iter()
                .find(|row| row.name == name)
                .unwrap_or_else(|| panic!("no row for {name}"))
                .measure
                .bytes
        };
        assert_eq!(bytes("apples/one.txt"), 6);
        assert_eq!(bytes("bananas/two.txt"), 0);
        assert_eq!(bytes("apples"), 6);
        assert_eq!(bytes("bananas"), 0);
    }
}

#[test]
fn a_link_from_outside_the_tree_still_counts() {
    let root = linked();
    let options = Options {
        display_depth: usize::MAX,
        ..logical()
    };
    let (total, _) = walk_and_dedupe(&options, &root.path().join("apples"));
    assert_eq!(total.bytes, 6);
}

#[test]
fn globs_match_the_way_the_shell_would() {
    assert!(matches("bin", "bin"));
    assert!(!matches("bin", "binary"));
    assert!(matches("*.log", "server.log"));
    assert!(!matches("*.log", "server.log.gz"));
    assert!(matches("*.log*", "server.log.gz"));
    assert!(matches("node_*", "node_modules"));
    assert!(matches("?ar", "tar"));
    assert!(!matches("?ar", "star"));
    assert!(matches("*", "anything"));
    assert!(matches("*", ""));
    assert!(matches("a*b*c", "axxbyyc"));
    assert!(!matches("a*b*c", "axxbyy"));

    // * and ? do not cross path separators.
    assert!(matches("foo/*.log", "foo/a.log"));
    assert!(!matches("foo/*.log", "foo/sub/a.log"));
    assert!(!matches("foo?bar", "foo/bar"));

    // ** matches across path separators, including zero intermediate segments.
    assert!(matches("**/a.log", "a.log"));
    assert!(matches("**/a.log", "x/a.log"));
    assert!(matches("**/a.log", "x/y/a.log"));
    assert!(!matches("**/a.log", "xa.log"));
    assert!(matches("a/**/b", "a/b"));
    assert!(matches("a/**/b", "a/x/b"));
    assert!(matches("a/**/b", "a/x/y/b"));
    assert!(!matches("a/**/b", "a/xb"));

    // Character classes and backslash escapes.
    assert!(matches("file[0-9].txt", "file4.txt"));
    assert!(!matches("file[0-9].txt", "filea.txt"));
    assert!(matches("file[!0-9].txt", "filea.txt"));
    assert!(!matches("file[!0-9].txt", "file4.txt"));
    assert!(matches(r"a\*b", "a*b"));
    assert!(!matches(r"a\*b", "axxb"));
}

#[test]
fn ignored_entries_leave_the_totals_as_well_as_the_rows() {
    let root = tree();
    let ignore = Ignore::new(&["assets".to_string()]);
    let options = Options {
        display_depth: 1,
        ignore,
        ..logical()
    };
    let walked = walk_directory(&options, root.path());
    assert_eq!(walked.measure.bytes, 14 + 7 + 100);
    assert!(!walked.rows.iter().any(|row| row.name == "assets"));
}

#[test]
fn leading_dot_slash_and_repeated_trailing_slashes_are_normalized() {
    let root = tree();
    for pattern in ["assets", "assets/", "assets///", "./assets", "./assets/"] {
        let options = Options {
            display_depth: 1,
            ignore: Ignore::new(&[pattern.to_string()]),
            ..logical()
        };
        let walked = walk_directory(&options, root.path());
        assert_eq!(walked.measure.bytes, 14 + 7 + 100, "pattern {pattern}");
    }
}

#[test]
fn a_pattern_with_a_slash_matches_the_relative_path() {
    let root = tree();
    for pattern in ["assets/a.bin", "./assets/a.bin", "**/a.bin"] {
        let by_path = Options {
            display_depth: usize::MAX,
            ignore: Ignore::new(&[pattern.to_string()]),
            ..logical()
        };
        let walked = walk_directory(&by_path, root.path());
        assert_eq!(walked.measure.bytes, 14 + 7 + 100, "pattern {pattern}");
    }

    let by_name = Options {
        display_depth: usize::MAX,
        ignore: Ignore::new(&["a.bin".to_string()]),
        ..logical()
    };
    let walked = walk_directory(&by_name, root.path());
    assert_eq!(walked.measure.bytes, 14 + 7 + 100);
}

#[test]
fn extension_colours_come_from_the_table() {
    let palette = Palette::parse("fi=plain:*.rs=rust:*.MD=doc");
    assert_eq!(
        palette.color(&row("main.rs", RowKind::File), "main.rs"),
        Some("rust")
    );
    assert_eq!(
        palette.color(&row("README.md", RowKind::File), "readme.md"),
        Some("doc")
    );
    assert_eq!(
        palette.color(&row("notes.txt", RowKind::File), "notes.txt"),
        Some("plain")
    );
}

#[test]
fn kind_outranks_extension() {
    let palette = Palette::parse("di=dir:ex=exec:ln=link:*.rs=rust");
    assert_eq!(
        palette.color(&row("src.rs", RowKind::Directory), "src.rs"),
        Some("dir")
    );
    assert_eq!(
        palette.color(&row("to.rs", RowKind::Link), "to.rs"),
        Some("link")
    );
    let mut runnable = row("build.rs", RowKind::File);
    runnable.executable = true;
    assert_eq!(palette.color(&runnable, "build.rs"), Some("exec"));
}

#[test]
fn a_later_entry_overrides_an_earlier_one() {
    let palette = Palette::parse("*.toml=first:*.toml=second:fi=one:fi=two");
    assert_eq!(
        palette.color(&row("Cargo.toml", RowKind::File), "cargo.toml"),
        Some("second")
    );
    assert_eq!(
        palette.color(&row("plain", RowKind::File), "plain"),
        Some("two")
    );
}

#[test]
fn icons_follow_the_eza_table() {
    assert_eq!(
        icon_for(&row("src", RowKind::Directory), &basename("src")),
        '\u{f115}'
    );
    assert_eq!(
        icon_for(&row("main.rs", RowKind::File), &basename("main.rs")),
        '\u{e68b}'
    );
    assert_eq!(
        icon_for(
            &row("deep/path/notes.md", RowKind::File),
            &basename("deep/path/notes.md")
        ),
        '\u{f48a}'
    );
    assert_eq!(
        icon_for(&row("README.md", RowKind::File), &basename("README.md")),
        '\u{f00ba}'
    );
    assert_eq!(
        icon_for(&row(".gitignore", RowKind::File), &basename(".gitignore")),
        '\u{f02a2}'
    );
    assert_eq!(
        icon_for(&row("mystery", RowKind::File), &basename("mystery")),
        '\u{f086f}'
    );
}

#[test]
fn table_aligns_unicode_widths_and_escapes_control_characters() {
    assert_eq!(sanitize_display("bad\x1b[2J\nname"), r"bad\u{1b}[2J\nname");

    let rows = vec![
        Row {
            name: "中文".to_string(),
            kind: RowKind::File,
            executable: false,
            measure: Measure {
                bytes: 100,
                ..Measure::default()
            },
        },
        Row {
            name: "abcd".to_string(),
            kind: RowKind::File,
            executable: false,
            measure: Measure {
                bytes: 200,
                ..Measure::default()
            },
        },
        Row {
            name: "x\x1b[31m".to_string(),
            kind: RowKind::File,
            executable: false,
            measure: Measure {
                bytes: 300,
                ..Measure::default()
            },
        },
    ];
    let total = Measure {
        bytes: 600,
        ..Measure::default()
    };
    let mut out = Vec::new();
    write_table(&mut out, &rows, total, false, false, None).unwrap();
    let rendered = String::from_utf8(out).unwrap();
    assert!(!rendered.contains('\x1b'));
    let lines: Vec<&str> = rendered.lines().collect();
    // "中文" (display width 4) and "abcd" (display width 4) must produce identical display width lines.
    assert_eq!(
        unicode_width::UnicodeWidthStr::width(lines[0]),
        unicode_width::UnicodeWidthStr::width(lines[1])
    );
    assert_eq!(
        unicode_width::UnicodeWidthStr::width(lines[1]),
        unicode_width::UnicodeWidthStr::width(lines[2])
    );
}

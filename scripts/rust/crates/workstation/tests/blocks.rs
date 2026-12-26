use workstation::blocks;

fn records(source: &str) -> Vec<(String, String, usize, String, bool)> {
    blocks::parse(source)
        .unwrap()
        .into_iter()
        .map(|entry| {
            let (key, value) = entry.split();
            let text = match &entry.value {
                Some(_) => format!("{key} = {value}"),
                None => key.to_string(),
            };
            (entry.block, entry.section, entry.number, text, entry.opens)
        })
        .collect()
}

fn record(
    block: &str,
    section: &str,
    number: usize,
    text: &str,
    opens: bool,
) -> (String, String, usize, String, bool) {
    (block.into(), section.into(), number, text.into(), opens)
}

#[test]
fn entries_carry_their_block_the_path_below_it_and_their_line() {
    let source = "# header\n{\n  a = 1\n}\n\nhost {\n  b\n  empty {}\n  hardware {\n    gpu = board#42 # note\n    disk {\n      size =\n    }\n  }\n  c = 2\n}\n";
    assert_eq!(
        records(source),
        [
            record("", "", 2, "", true),
            record("", "", 3, "a = 1", false),
            record("host", "", 6, "", true),
            record("host", "", 7, "b", false),
            record("host", "empty", 8, "", true),
            record("host", "hardware", 9, "", true),
            record("host", "hardware", 10, "gpu = board#42", false),
            record("host", "hardware/disk", 11, "", true),
            record("host", "hardware/disk", 12, "size = ", false),
            record("host", "", 15, "c = 2", false),
        ]
    );
}

#[test]
fn an_item_differs_from_a_key_without_a_value() {
    let entries = blocks::parse("a {\n  item\n  key =\n}").unwrap();
    assert_eq!(entries[1].value, None);
    assert_eq!(entries[2].value.as_deref(), Some(""));
    assert_eq!(entries[1].split(), ("item", ""));
    assert_eq!(entries[2].split(), ("key", ""));
}

#[test]
fn a_consumer_without_nested_blocks_names_the_one_it_found() {
    let entries = blocks::parse("a {\n  b {\n    c\n  }\n}\n{\n  d {}\n}").unwrap();
    assert!(entries[0].flat().is_ok());
    assert_eq!(
        entries[1].flat().unwrap_err(),
        "line 2: a takes no nested block: b"
    );
    assert_eq!(
        entries[4].flat().unwrap_err(),
        "line 7: the unnamed block takes no nested block: d"
    );
}

#[test]
fn malformed_text_fails_before_consumers_receive_entries() {
    assert_eq!(
        blocks::parse("a {\n  b = 1").unwrap_err(),
        "line 1: missing } for a"
    );
    assert_eq!(
        blocks::parse("value = 1").unwrap_err(),
        "line 1: entry outside a block"
    );
}

#[test]
fn missing_file_is_empty_but_invalid_content_is_an_error() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("profile.dotfile");
    assert!(blocks::read(&path).unwrap().is_empty());
    std::fs::write(&path, "outside").unwrap();
    let error = blocks::read(&path).unwrap_err();
    assert!(error.contains("profile.dotfile"));
    assert!(error.contains("line 1"));
}

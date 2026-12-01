#![forbid(unsafe_code)]

use dot_code_workspace::snippet::{Diagnostic, Params, Position, Range, Severity, markdown};

fn render(path: &str, root: Option<&str>, text: &str) -> String {
    markdown(&Params {
        path: path.into(),
        root: root.map(Into::into),
        text: text.into(),
        diagnostics: Vec::new(),
    })
}

fn problems(diagnostics: Vec<Diagnostic>) -> String {
    let rendered = markdown(&Params {
        path: "/repo/a.ts".into(),
        root: Some("/repo".into()),
        text: "let a = 1;\n".into(),
        diagnostics,
    });
    rendered
        .split_once("let a = 1;\n```\n")
        .map(|(_, problems)| problems.to_owned())
        .unwrap()
}

fn diagnostic(severity: Severity, lines: (u32, u32), message: &str) -> Diagnostic {
    Diagnostic {
        severity,
        range: Range {
            start: Position {
                line: lines.0,
                character: 2,
            },
            end: Position {
                line: lines.1,
                character: 4,
            },
        },
        message: message.into(),
        source: None,
        code: None,
        href: None,
        hover: Vec::new(),
    }
}

#[test]
fn files_in_the_workspace_use_their_relative_path() {
    assert_eq!(
        render("/repo/src/main.rs", Some("/repo"), "fn main() {}\n"),
        "---\n## **src/main.rs:**\n```rs\nfn main() {}\n```\n---\n\n"
    );
}

#[test]
fn files_outside_the_workspace_keep_their_absolute_path() {
    assert_eq!(
        render("/elsewhere/a.go", Some("/repo"), "package a\n"),
        "---\n## **/elsewhere/a.go:**\n```go\npackage a\n```\n---\n\n"
    );
    assert_eq!(
        render("Untitled-1", None, "draft\n"),
        "---\n## **Untitled-1:**\n```\ndraft\n```\n---\n\n"
    );
}

#[test]
fn the_language_is_the_last_extension_of_the_name() {
    assert_eq!(
        render("/repo/a.test.tsx", None, "").lines().nth(2),
        Some("```tsx")
    );
    assert_eq!(
        render("/repo/.zshrc", None, "").lines().nth(2),
        Some("```zshrc")
    );
    assert_eq!(
        render("/repo.d/Dockerfile", None, "").lines().nth(2),
        Some("```")
    );
}

#[test]
fn text_without_a_trailing_newline_still_closes_the_fence() {
    assert_eq!(
        render("/repo/a.txt", Some("/repo"), "last"),
        "---\n## **a.txt:**\n```txt\nlast\n```\n---\n\n"
    );
    assert_eq!(
        render("/repo/a.txt", Some("/repo"), ""),
        "---\n## **a.txt:**\n```txt\n```\n---\n\n"
    );
}

#[test]
fn the_fence_outgrows_backticks_in_the_text() {
    assert_eq!(
        render("/repo/README.md", Some("/repo"), "```sh\nls\n```\n"),
        "---\n## **README.md:**\n````md\n```sh\nls\n```\n````\n---\n\n"
    );
}

#[test]
fn no_diagnostics_leave_only_the_closing_rule() {
    assert_eq!(problems(Vec::new()), "---\n\n");
}

#[test]
fn errors_come_before_warnings_and_each_section_is_sorted_by_line() {
    assert_eq!(
        problems(vec![
            diagnostic(Severity::Warning, (0, 1), "unused"),
            diagnostic(Severity::Error, (9, 9), "later"),
            diagnostic(Severity::Error, (8, 15), "earlier"),
        ]),
        "### Errors:\n\n- Line 9-16: earlier\n\n- Line 10: later\n\n\
         ### Warnings:\n\n- Line 1-2: unused\n\n---\n\n"
    );
}

#[test]
fn a_range_ending_at_the_start_of_a_line_excludes_that_line() {
    let mut whole_line = diagnostic(Severity::Error, (3, 4), "whole line");
    whole_line.range.end.character = 0;
    assert_eq!(
        problems(vec![whole_line]),
        "### Errors:\n\n- Line 4: whole line\n\n---\n\n"
    );
}

#[test]
fn the_source_and_code_follow_the_message_with_the_code_linked() {
    let mut linked = diagnostic(Severity::Error, (0, 0), "unsafe");
    linked.source = Some("oxc".into());
    linked.code = Some("typescript(no-unsafe-assignment)".into());
    linked.href = Some("https://oxc.rs/rule".into());
    let mut plain = diagnostic(Severity::Error, (1, 1), "not assignable");
    plain.source = Some("ts".into());
    plain.code = Some("2322".into());
    assert_eq!(
        problems(vec![linked, plain]),
        "### Errors:\n\n\
         - Line 1: unsafe oxc[typescript(no-unsafe-assignment)](https://oxc.rs/rule)\n\n\
         - Line 2: not assignable ts(2322)\n\n---\n\n"
    );
}

#[test]
fn multiline_messages_and_hovers_stay_inside_their_item() {
    let mut nested = diagnostic(Severity::Error, (0, 0), "first\nsecond  ");
    nested.hover = vec![
        "```ts\nfunction confirm(): boolean\n```\n\nDocs".into(),
        "```ts\nfunction confirm(): boolean\n```\n\nDocs".into(),
        "  ".into(),
    ];
    assert_eq!(
        problems(vec![nested]),
        "### Errors:\n\n- Line 1: first\n  second\n\n  \
         ```ts\n  function confirm(): boolean\n  ```\n\n  Docs\n\n---\n\n"
    );
}

#[test]
fn identical_diagnostics_from_two_tools_render_once() {
    let twice = diagnostic(Severity::Warning, (2, 2), "same");
    assert_eq!(
        problems(vec![twice.clone(), twice]),
        "### Warnings:\n\n- Line 3: same\n\n---\n\n"
    );
}

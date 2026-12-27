
use std::path::{Path, PathBuf};

use dotfmt::app::{
    Buffer, FixMode, InspectBufferOutcome, Inspection, Operation, Outcome, Request, Session,
};
use dotfmt_core::diagnostic::Diagnostic;
use dotfmt_core::edit::{Applicability, apply_fixes};
use dotfmt_core::language::Language;
use lsp_types::Uri;

use crate::uri;

pub fn language_for(language_id: &str) -> Option<Language> {
    match language_id {
        "bibtex" => Some(Language::Bib),
        "chatagent" | "instructions" | "markdown" | "prompt" | "skill" => Some(Language::Markdown),
        "dockercompose" | "yaml" => Some(Language::Yaml),
        "dotenv" => Some(Language::Env),
        "dotfile" | "dotfmt" | "properties" => Some(Language::Conf),
        "ignore" => Some(Language::Ignore),
        "ini" | "ssh_config" => Some(Language::Ini),
        "json" | "jsonc" | "jsonl" => Some(Language::Json),
        "latex" | "tex" => Some(Language::Latex),
        "lua" => Some(Language::Lua),
        "toml" => Some(Language::Toml),
        "typescript" | "typescriptreact" => Some(Language::TypeScript),
        "javascript" | "javascriptreact" => Some(Language::Javascript),
        "css" | "scss" | "sass" | "less" | "tailwindcss" | "tailwind" => Some(Language::Css),
        "html" | "vue" | "svelte" | "astro" => Some(Language::Html),
        _ => None,
    }
}

pub fn forced(path: &Path, uri: &Uri, language_id: &str) -> Vec<Language> {
    let mapped = Language::for_path(path);
    // conf and most other languages reject the ssh dialect, so the mode outranks the filename
    let ssh = language_id == "ssh_config" && mapped != Some(Language::Ini);
    if !crate::uri::is_file(uri) || mapped.is_none() || ssh {
        language_for(language_id).into_iter().collect()
    } else {
        Vec::new()
    }
}

pub fn buffer_path(uri: &Uri, language_id: &str) -> Option<PathBuf> {
    uri::path(uri).or_else(|| stdin_path(language_id))
}

pub fn stdin_path(language_id: &str) -> Option<PathBuf> {
    let path = match language_id {
        "typescriptreact" => Path::new("stdin.tsx"),
        "javascriptreact" => Path::new("stdin.jsx"),
        "scss" => Path::new("stdin.scss"),
        "sass" => Path::new("stdin.sass"),
        "less" => Path::new("stdin.less"),
        "tailwindcss" | "tailwind" => Path::new("stdin.css"),
        "jsonc" => Path::new("stdin.jsonc"),
        "jsonl" => Path::new("stdin.jsonl"),
        "vue" => Path::new("stdin.vue"),
        "svelte" => Path::new("stdin.svelte"),
        "astro" => Path::new("stdin.astro"),
        "ssh_config" => Path::new("ssh_config"),
        _ => language_for(language_id)?.default_stdin(),
    };
    Some(path.to_path_buf())
}

pub fn is_typescript(path: &Path) -> bool {
    matches!(
        path.extension().and_then(|extension| extension.to_str()),
        Some("ts" | "tsx" | "mts" | "cts" | "js" | "jsx" | "mjs" | "cjs")
    )
}

pub fn dialect_hint(language_id: &str) -> Option<&'static str> {
    match language_id {
        "tailwindcss" | "tailwind" => Some("tailwindcss"),
        "ssh_config" => Some("ssh"),
        _ => None,
    }
}

#[allow(clippy::collapsible_match)]
pub fn format(
    session: &mut Session,
    path: &Path,
    text: &str,
    languages: Vec<Language>,
    fixes: bool,
) -> Result<String, Vec<Diagnostic>> {
    format_with_dialect(session, path, text, languages, fixes, None)
}

#[allow(clippy::collapsible_match)]
pub fn format_with_dialect(
    session: &mut Session,
    path: &Path,
    text: &str,
    languages: Vec<Language>,
    fixes: bool,
    dialect: Option<&str>,
) -> Result<String, Vec<Diagnostic>> {
    let request = Request {
        operation: Operation::Format {
            targets: Vec::new(),
            buffer: Some(Buffer {
                path: path.to_path_buf(),
                input: text.as_bytes().to_vec(),
            }),
            check: false,
            fixes,
        },
        languages,
        dialect: dialect.map(str::to_owned),
        clean: false,
    };
    match session.run(request)? {
        Outcome::Formatted { buffer, .. } => match buffer {
            Some(outcome) => formatted(outcome),
            None => Ok(text.to_owned()),
        },
        _ => Ok(text.to_owned()),
    }
}

fn drop_tsc_findings(mut inspection: Inspection) -> Inspection {
    inspection
        .findings
        .retain(|finding| !finding.code.starts_with("tsc-"));
    inspection
}

fn formatted(outcome: dotfmt::app::BufferOutcome) -> Result<String, Vec<Diagnostic>> {
    outcome
        .result
        .map(|change| String::from_utf8_lossy(&change.output).into_owned())
        .map_err(|error| vec![error])
}

pub fn inspect_errors(
    session: &mut Session,
    path: &Path,
    text: &str,
    languages: Vec<Language>,
) -> Result<Vec<dotfmt_core::edit::Finding>, Vec<Diagnostic>> {
    let inspection = inspect(session, path, text, languages, FixMode::None)?;
    Ok(inspection
        .findings
        .into_iter()
        .filter(|finding| finding.severity == dotfmt_core::edit::Severity::Error)
        .collect())
}

pub fn organize(
    session: &mut Session,
    path: &Path,
    text: &str,
    languages: Vec<Language>,
) -> Result<String, Vec<Diagnostic>> {
    let inspection = inspect(session, path, text, languages.clone(), FixMode::Unsafe)?;
    let selected: Vec<&dotfmt_core::edit::Fix> = inspection
        .fixes
        .iter()
        .filter(|fix| {
            fix.kind.contains("organizeImports") && fix.applicability == Applicability::Safe
        })
        .collect();
    if selected.is_empty() {
        return format(session, path, &inspection.before, languages, false);
    }
    let organized = apply_fixes(text, &selected).map_err(|error| {
        vec![Diagnostic::new(
            dotfmt_core::diagnostic::DiagnosticKind::Internal,
            format!("fix edits: {error}"),
        )]
    })?;
    format(session, path, &organized, languages, false)
}

#[allow(clippy::collapsible_match)]
pub fn inspect(
    session: &mut Session,
    path: &Path,
    text: &str,
    languages: Vec<Language>,
    fix: FixMode,
) -> Result<Inspection, Vec<Diagnostic>> {
    inspect_with_project(session, path, text, languages, fix, false)
}

#[allow(clippy::collapsible_match, clippy::too_many_arguments)]
pub fn inspect_with_project(
    session: &mut Session,
    path: &Path,
    text: &str,
    languages: Vec<Language>,
    fix: FixMode,
    project_analysis: bool,
) -> Result<Inspection, Vec<Diagnostic>> {
    let request = Request {
        operation: Operation::Inspect {
            targets: Vec::new(),
            buffer: Some(Buffer {
                path: path.to_path_buf(),
                input: text.as_bytes().to_vec(),
            }),
            fix,
            diff: false,
            json: false,
            type_aware: Some(false),
            project_analysis,
        },
        languages,
        dialect: None,
        clean: false,
    };
    match session.run(request)? {
        Outcome::Inspected { buffer, .. } => match buffer {
            Some(InspectBufferOutcome { result, .. }) => {
                result.map(drop_tsc_findings).map_err(|error| vec![error])
            }
            None => Ok(Inspection {
                findings: Vec::new(),
                fixes: Vec::new(),
                applied: Vec::new(),
                before: text.to_owned(),
                after: text.to_owned(),
                changed: false,
                diff: None,
            }),
        },
        _ => Ok(Inspection {
            findings: Vec::new(),
            fixes: Vec::new(),
            applied: Vec::new(),
            before: text.to_owned(),
            after: text.to_owned(),
            changed: false,
            diff: None,
        }),
    }
}

#[cfg(test)]
mod tests {
    use std::str::FromStr;

    use super::*;

    #[test]
    fn maps_editor_language_ids() {
        assert_eq!(language_for("typescriptreact"), Some(Language::TypeScript));
        assert_eq!(language_for("svelte"), Some(Language::Html));
        assert_eq!(language_for("scss"), Some(Language::Css));
        assert_eq!(language_for("tailwindcss"), Some(Language::Css));
        assert_eq!(language_for("tailwind"), Some(Language::Css));
        assert_eq!(language_for("ssh_config"), Some(Language::Ini));
        assert_eq!(language_for("plaintext"), None);
    }

    #[test]
    fn untitled_buffers_get_a_stdin_name() {
        let uri = Uri::from_str("untitled:Untitled-1").unwrap();
        assert_eq!(
            buffer_path(&uri, "json").as_deref(),
            Some(Path::new("stdin.json"))
        );
        assert_eq!(
            buffer_path(&uri, "typescriptreact").as_deref(),
            Some(Path::new("stdin.tsx"))
        );
        assert_eq!(
            buffer_path(&uri, "scss").as_deref(),
            Some(Path::new("stdin.scss"))
        );
        assert_eq!(
            buffer_path(&uri, "tailwindcss").as_deref(),
            Some(Path::new("stdin.css"))
        );
        for (language_id, expected) in [
            ("typescriptreact", "stdin.tsx"),
            ("javascriptreact", "stdin.jsx"),
            ("scss", "stdin.scss"),
            ("sass", "stdin.sass"),
            ("less", "stdin.less"),
            ("tailwindcss", "stdin.css"),
            ("tailwind", "stdin.css"),
            ("jsonc", "stdin.jsonc"),
            ("ssh_config", "ssh_config"),
        ] {
            assert_eq!(
                stdin_path(language_id).as_deref(),
                Some(Path::new(expected)),
                "{language_id}"
            );
        }
        assert_eq!(stdin_path("plaintext"), None);
        assert!(forced(Path::new("stdin.json"), &uri, "json").contains(&Language::Json));
    }

    #[test]
    fn tailwindcss_language_id_forces_the_css_language() {
        let untitled = Uri::from_str("untitled:tailwind").unwrap();
        assert_eq!(dialect_hint("tailwindcss"), Some("tailwindcss"));
        assert_eq!(dialect_hint("tailwind"), Some("tailwindcss"));
        assert_eq!(dialect_hint("css"), None);
        assert_eq!(
            forced(Path::new("stdin.css"), &untitled, "tailwindcss"),
            vec![Language::Css]
        );

        let file = Uri::from_str("file:///tmp/globals.css").unwrap();
        assert!(forced(Path::new("/tmp/globals.css"), &file, "tailwindcss").is_empty());
        assert_eq!(dialect_hint("tailwindcss"), Some("tailwindcss"));
    }

    #[test]
    fn ssh_config_language_id_forces_the_ssh_dialect() {
        assert_eq!(dialect_hint("ssh_config"), Some("ssh"));
        assert_eq!(dialect_hint("ini"), None);
        for (path, expected) in [
            ("/home/u/.ssh/config", Vec::new()),
            ("/home/u/.ssh/config.d/50-servers", Vec::new()),
            ("/home/u/.ssh/config.backup", vec![Language::Ini]),
            ("/home/u/ssh.config", vec![Language::Ini]),
        ] {
            let uri = Uri::from_str(&format!("file://{path}")).unwrap();
            assert_eq!(
                forced(Path::new(path), &uri, "ssh_config"),
                expected,
                "{path}"
            );
        }
    }
}

use std::collections::{BTreeSet, HashSet};
use std::path::Path;

use dotfmt::app::validate_settings;
use dotfmt_core::config::{Setting as Applied, Settings, check_source};
use dotfmt_core::language::Language;

use super::inherit::Inherited;
use super::schema::schema;
use super::syntax::{
    Block, EXCLUDED_FILES, Entry, Files, INCLUDED_FILES, Kind, Setting, Span, Tree, Value,
};

const LANGUAGE_LISTS: [&str; 2] = ["included_languages", "excluded_languages"];
const SIMILARITY: f64 = 0.85;
const CONTAINED: f64 = 0.9;

#[derive(Debug)]
pub struct Problem {
    pub span: Span,
    pub message: String,
    pub fix: Option<Fix>,
    engine: bool,
}

#[derive(Debug)]
pub enum Fix {
    Replace { span: Span, text: String },
    Remove { span: Span, title: &'static str },
}

impl Fix {
    pub fn title(&self) -> String {
        match self {
            Self::Replace { text, .. } => format!("Change to '{text}'"),
            Self::Remove { title, .. } => (*title).to_owned(),
        }
    }

    pub fn edit(&self) -> (Span, &str) {
        match self {
            Self::Replace { span, text } => (span.clone(), text),
            Self::Remove { span, .. } => (span.clone(), ""),
        }
    }
}

pub fn validate(text: &str, tree: &Tree, path: &Path, inherited: &Inherited) -> Vec<Problem> {
    let mut checker = Checker {
        text,
        path,
        problems: Vec::new(),
        files: [false; 2],
    };
    for error in &tree.errors {
        checker.report(error.span.clone(), error.message, None);
    }
    let mut globals = Vec::new();
    let mut global_seen = false;
    let mut declared = BTreeSet::new();
    let mut languages = Vec::new();
    for block in &tree.blocks {
        match block.kind {
            Kind::Global if std::mem::replace(&mut global_seen, true) => {
                checker.duplicate_block(block, "duplicate global block".into());
            }
            Kind::Global => checker.global(block, &mut globals),
            Kind::Files(files) => checker.files(block, files),
            Kind::Language(language) if !declared.insert(language) => {
                checker.duplicate_block(block, format!("duplicate {} block", language.name()));
            }
            Kind::Language(language) => languages.push((language, block)),
            Kind::Unknown => {
                let fix = nearest(&block.name, block_names()).map(|text| Fix::Replace {
                    span: block.name_span.clone(),
                    text,
                });
                checker.report(
                    block.name_span.clone(),
                    format!("unknown language '{}'", block.name),
                    fix,
                );
            }
        }
    }
    let mut rejected = HashSet::new();
    for language in Language::ALL {
        let mut accepted = inherited.base(language);
        if validate_settings(language, &accepted).is_err() {
            accepted.clear();
        }
        for setting in &globals {
            let Some(value) = &setting.value else {
                continue;
            };
            let mut candidate = accepted.clone();
            candidate.insert(setting.key.clone(), checker.applied(value, true));
            match validate_settings(language, &candidate) {
                Ok(()) => accepted = candidate,
                Err(error) if rejected.insert(setting.span.start) => checker.engine(
                    value.span.clone(),
                    format!("{}: {}", language.name(), error.message),
                    None,
                ),
                Err(_) => {}
            }
        }
        if let Some((_, block)) = languages.iter().find(|(declared, _)| *declared == language) {
            checker.language(block, language, accepted);
        }
    }
    match check_source(text, path) {
        Ok(()) => checker.problems.retain(|problem| problem.engine),
        Err(error) => {
            let line = error.line.unwrap_or(1);
            if !checker
                .problems
                .iter()
                .any(|problem| checker.line(problem.span.start) == line)
            {
                checker.report(line_span(text, line), error.message, None);
            }
        }
    }
    checker
        .problems
        .sort_by_key(|problem| (problem.span.start, problem.span.end));
    checker.problems
}

struct Checker<'a> {
    text: &'a str,
    path: &'a Path,
    problems: Vec<Problem>,
    files: [bool; 2],
}

impl Checker<'_> {
    fn report(&mut self, span: Span, message: impl Into<String>, fix: Option<Fix>) {
        self.problems.push(Problem {
            span,
            message: message.into(),
            fix,
            engine: false,
        });
    }

    fn engine(&mut self, span: Span, message: impl Into<String>, fix: Option<Fix>) {
        self.problems.push(Problem {
            span,
            message: message.into(),
            fix,
            engine: true,
        });
    }

    fn line(&self, offset: usize) -> usize {
        self.text[..offset.min(self.text.len())]
            .bytes()
            .filter(|byte| *byte == b'\n')
            .count()
            + 1
    }

    fn applied(&self, value: &Value, global: bool) -> Applied {
        Applied {
            value: value.text.clone(),
            source: self.path.to_path_buf(),
            line: self.line(value.span.start),
            global,
        }
    }

    fn duplicate_block(&mut self, block: &Block, message: String) {
        let span = if block.name_span.is_empty() {
            block.open..block.open + 1
        } else {
            block.name_span.clone()
        };
        self.report(
            span,
            message,
            Some(Fix::Remove {
                span: whole_lines(self.text, &block.span),
                title: "Remove duplicate block",
            }),
        );
    }

    fn duplicate_setting(&mut self, setting: &Setting) {
        self.report(
            setting.key_span.clone(),
            format!("duplicate setting '{}'", setting.key),
            Some(Fix::Remove {
                span: whole_lines(self.text, &setting.span),
                title: "Remove duplicate setting",
            }),
        );
    }

    fn files(&mut self, block: &Block, files: Files) {
        if std::mem::replace(&mut self.files[files as usize], true) {
            self.duplicate_block(block, format!("duplicate {} block", files.name()));
        }
    }

    fn nested(&mut self, block: &Block) {
        let span = if block.name_span.is_empty() {
            block.open..block.open + 1
        } else {
            block.name_span.clone()
        };
        let fix = nearest(&block.name, [INCLUDED_FILES, EXCLUDED_FILES]).map(|text| Fix::Replace {
            span: block.name_span.clone(),
            text,
        });
        self.report(
            span,
            format!("unknown nested block '{}'", block.name),
            fix.filter(|_| !block.name_span.is_empty()),
        );
    }

    fn global(&mut self, block: &Block, globals: &mut Vec<Setting>) {
        let mut seen = HashSet::new();
        for entry in &block.entries {
            match entry {
                Entry::Setting(setting) => {
                    let Some(spec) = schema().setting(None, &setting.key) else {
                        let keys = schema().global().keys().map(String::as_str);
                        let fix = nearest(&setting.key, keys)
                            .filter(|key| !seen.contains(key.as_str()))
                            .map(|text| Fix::Replace {
                                span: setting.key_span.clone(),
                                text,
                            });
                        self.report(
                            setting.key_span.clone(),
                            format!("unknown global setting '{}'", setting.key),
                            fix,
                        );
                        continue;
                    };
                    if !seen.insert(setting.key.as_str()) {
                        self.duplicate_setting(setting);
                        continue;
                    }
                    let Some(value) = &setting.value else {
                        continue;
                    };
                    let key = setting.key.as_str();
                    if LANGUAGE_LISTS.contains(&key) {
                        self.language_list(value);
                        continue;
                    }
                    let valid = match key {
                        "width" | "indent" => {
                            let valid = value.text.parse::<usize>().is_ok_and(|number| number > 0);
                            if !valid {
                                self.report(
                                    value.span.clone(),
                                    format!("{key} must be a positive integer"),
                                    None,
                                );
                            }
                            valid
                        }
                        _ => {
                            let values = spec.values();
                            let valid = values.is_empty() || values.contains(&value.text);
                            if !valid {
                                let fix = nearest(&value.text, values.iter().map(String::as_str))
                                    .map(|text| Fix::Replace {
                                        span: value.span.clone(),
                                        text,
                                    });
                                self.report(
                                    value.span.clone(),
                                    format!("{key} must be {}", list(&values)),
                                    fix,
                                );
                            }
                            valid
                        }
                    };
                    if valid {
                        globals.push(setting.clone());
                    }
                }
                Entry::Block(nested) => match nested.kind {
                    Kind::Files(files) => self.files(nested, files),
                    _ => self.nested(nested),
                },
                Entry::Pattern(_) => {}
            }
        }
    }

    fn language_list(&mut self, value: &Value) {
        let items = if value.quoted {
            list_items(&value.text, 0)
                .into_iter()
                .map(|(_, item)| (value.span.clone(), item))
                .collect()
        } else {
            list_items(&self.text[value.span.clone()], value.span.start)
        };
        for (span, item) in items {
            if Language::parse(item).is_err() {
                let fix = nearest(item, language_names())
                    .filter(|_| !value.quoted)
                    .map(|text| Fix::Replace {
                        span: span.clone(),
                        text,
                    });
                self.report(span, format!("unknown language '{item}'"), fix);
            }
        }
    }

    fn language(&mut self, block: &Block, language: Language, mut accepted: Settings) {
        let mut seen = HashSet::new();
        let mut files = [false; 2];
        for entry in &block.entries {
            match entry {
                Entry::Setting(setting) => {
                    if !seen.insert(setting.key.as_str()) {
                        self.duplicate_setting(setting);
                        continue;
                    }
                    let Some(value) = &setting.value else {
                        continue;
                    };
                    let spec = schema().setting(Some(language), &setting.key);
                    if setting.key == "enabled" {
                        if !matches!(value.text.as_str(), "true" | "false") {
                            let fix =
                                nearest(&value.text, ["true", "false"]).map(|text| Fix::Replace {
                                    span: value.span.clone(),
                                    text,
                                });
                            self.report(value.span.clone(), "enabled must be true or false", fix);
                        }
                        continue;
                    }
                    let mut candidate = accepted.clone();
                    candidate.insert(setting.key.clone(), self.applied(value, false));
                    let error = match validate_settings(language, &candidate) {
                        Ok(()) => {
                            accepted = candidate;
                            continue;
                        }
                        Err(error) => error,
                    };
                    match spec {
                        None => {
                            let keys = schema().language(language).map(|(key, _)| key);
                            let fix = nearest(&setting.key, keys)
                                .filter(|key| !seen.contains(key.as_str()))
                                .map(|text| Fix::Replace {
                                    span: setting.key_span.clone(),
                                    text,
                                });
                            self.engine(setting.key_span.clone(), error.message, fix);
                        }
                        Some(spec) => {
                            let values = spec.values();
                            let fix = nearest(&value.text, values.iter().map(String::as_str)).map(
                                |text| Fix::Replace {
                                    span: value.span.clone(),
                                    text,
                                },
                            );
                            self.engine(value.span.clone(), error.message, fix);
                        }
                    }
                }
                Entry::Block(nested) => match nested.kind {
                    Kind::Files(kind) => {
                        if std::mem::replace(&mut files[kind as usize], true) {
                            self.duplicate_block(
                                nested,
                                format!("duplicate {} block", kind.name()),
                            );
                        }
                    }
                    _ => self.nested(nested),
                },
                Entry::Pattern(_) => {}
            }
        }
    }
}

pub fn language_names() -> impl Iterator<Item = &'static str> {
    Language::ALL
        .into_iter()
        .flat_map(|language| language.aliases().iter().copied())
}

fn block_names() -> impl Iterator<Item = &'static str> {
    language_names().chain([INCLUDED_FILES, EXCLUDED_FILES])
}

pub fn list_items(text: &str, base: usize) -> Vec<(Span, &str)> {
    let trimmed = text.trim();
    let offset = text.len() - text.trim_start().len();
    let (inner, offset) = match trimmed
        .strip_prefix('[')
        .and_then(|inner| inner.strip_suffix(']'))
    {
        Some(inner) => (inner, offset + 1),
        None => (trimmed, offset),
    };
    let mut items = Vec::new();
    let mut start = None;
    for (index, ch) in inner.char_indices().chain([(inner.len(), ',')]) {
        let separator = ch == ',' || ch.is_whitespace();
        match (start, separator) {
            (None, false) => start = Some(index),
            (Some(begin), true) => {
                items.push((
                    base + offset + begin..base + offset + index,
                    &inner[begin..index],
                ));
                start = None;
            }
            _ => {}
        }
    }
    items
}

fn nearest<'a>(input: &str, candidates: impl IntoIterator<Item = &'a str>) -> Option<String> {
    candidates
        .into_iter()
        .map(|candidate| (similarity(input, candidate), candidate))
        .filter(|(score, candidate)| *score >= SIMILARITY && *candidate != input)
        .max_by(|left, right| left.0.total_cmp(&right.0))
        .map(|(_, candidate)| candidate.to_owned())
}

fn similarity(input: &str, candidate: &str) -> f64 {
    let contained = input.len().min(candidate.len()) >= 4
        && (candidate.contains(input) || input.contains(candidate));
    strsim::jaro_winkler(input, candidate).max(if contained { CONTAINED } else { 0.0 })
}

fn list(values: &[String]) -> String {
    match values {
        [] => String::new(),
        [only] => only.clone(),
        [first, second] => format!("{first} or {second}"),
        [head @ .., last] => format!("{}, or {last}", head.join(", ")),
    }
}

fn line_span(text: &str, line: usize) -> Span {
    let start = text
        .split_inclusive('\n')
        .take(line.saturating_sub(1))
        .map(str::len)
        .sum::<usize>()
        .min(text.len());
    let raw = text[start..].split('\n').next().unwrap_or("");
    let leading = raw.len() - raw.trim_start().len();
    let content = raw.trim();
    if content.is_empty() {
        start..start + raw.len()
    } else {
        start + leading..start + leading + content.len()
    }
}

fn whole_lines(text: &str, span: &Span) -> Span {
    let line_start = text[..span.start].rfind('\n').map_or(0, |index| index + 1);
    let line_end = text[span.end..]
        .find('\n')
        .map_or(text.len(), |index| span.end + index + 1);
    let alone = text[line_start..span.start].trim().is_empty()
        && text[span.end..line_end].trim().is_empty();
    if alone {
        line_start..line_end
    } else {
        span.clone()
    }
}

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use ec4rs::property::{
    EndOfLine, FinalNewline, IndentSize, IndentStyle, MaxLineLen, TabWidth, TrimTrailingWs,
};
use ec4rs::rawvalue::RawValue;
use ec4rs::{ConfigFile, Properties, PropertiesSource, Section};

use super::Setting;
use crate::diagnostic::{Diagnostic, DiagnosticKind};
use crate::language::Language;

const FILE_NAME: &str = ".editorconfig";

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(super) struct Value {
    key: &'static str,
    value: String,
    source: PathBuf,
    line: usize,
}

impl Value {
    fn applies_to(&self, language: Language) -> bool {
        use Language::*;
        match self.key {
            "indent_type" => matches!(
                language,
                Bib | Css | Html | Ini | Latex | Lua | Plist | TypeScript | Javascript
            ),
            "line_endings" => !matches!(language, Conf | Json | Markdown),
            "trim_trailing_whitespace" => matches!(language, Env | Ignore),
            _ => true,
        }
    }

    fn setting(&self, value: &str, global: bool) -> Setting {
        Setting {
            value: value.to_owned(),
            source: self.source.clone(),
            line: self.line,
            global,
        }
    }
}

pub(super) fn settings(values: &[Value], language: Language) -> BTreeMap<&'static str, Setting> {
    let mut settings = BTreeMap::new();
    for value in values.iter().filter(|value| value.applies_to(language)) {
        let global = matches!(value.key, "indent" | "width" | "final_newline");
        settings.insert(value.key, value.setting(&value.value, global));
    }
    if language == Language::Json
        && let Some(tabs) = values
            .iter()
            .find(|value| value.key == "indent_type" && value.value == "tabs")
    {
        settings.insert("indent", tabs.setting("-1", false));
    }
    settings
}

struct File {
    directory: PathBuf,
    sections: Vec<Section>,
}

type Chain = Arc<Vec<Arc<File>>>;

#[derive(Default)]
pub(super) struct EditorConfigs {
    chains: Mutex<HashMap<PathBuf, Chain>>,
}

impl EditorConfigs {
    pub(super) fn values(&self, path: &Path) -> Result<Vec<Value>, Diagnostic> {
        let Some(directory) = path.parent() else {
            return Ok(Vec::new());
        };
        let chain = self.chain(directory)?;
        if chain.is_empty() {
            return Ok(Vec::new());
        }
        let mut properties = Properties::new();
        for file in chain.iter() {
            let relative = path.strip_prefix(&file.directory).unwrap_or(path);
            for section in &file.sections {
                let _ = section.apply_to(&mut properties, relative);
            }
        }
        Ok(values(&properties))
    }

    fn chain(&self, directory: &Path) -> Result<Chain, Diagnostic> {
        if let Some(found) = self.cached().get(directory) {
            return Ok(Arc::clone(found));
        }
        let found = read(&directory.join(FILE_NAME))?;
        let mut chain = match (&found, directory.parent()) {
            (Some((_, true)), _) | (_, None) => Vec::new(),
            (_, Some(parent)) => (*self.chain(parent)?).clone(),
        };
        chain.extend(found.map(|(file, _)| Arc::new(file)));
        let chain = Arc::new(chain);
        self.cached()
            .insert(directory.to_path_buf(), Arc::clone(&chain));
        Ok(chain)
    }

    fn cached(&self) -> std::sync::MutexGuard<'_, HashMap<PathBuf, Chain>> {
        self.chains.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

fn read(path: &Path) -> Result<Option<(File, bool)>, Diagnostic> {
    if !path.is_file() {
        return Ok(None);
    }
    let mut file = ConfigFile::open(path)
        .map_err(|error| Diagnostic::new(DiagnosticKind::Io, error.to_string()).with_path(path))?;
    let root = file.reader.is_root;
    let mut sections = Vec::new();
    while let Some(section) = file.next() {
        sections.push(
            section.map_err(|error| {
                Diagnostic::config(path, file.reader.line_no(), error.to_string())
            })?,
        );
    }
    let directory = path.parent().map(Path::to_path_buf).unwrap_or_default();
    Ok(Some((
        File {
            directory,
            sections,
        },
        root,
    )))
}

fn values(properties: &Properties) -> Vec<Value> {
    let mut values = Vec::new();
    let indent = match properties.get::<IndentSize>() {
        Ok(IndentSize::Value(size)) => Some((size, properties.get_raw::<IndentSize>())),
        _ => match properties.get::<TabWidth>() {
            Ok(TabWidth::Value(size)) => Some((size, properties.get_raw::<TabWidth>())),
            Err(_) => None,
        },
    };
    if let Some((size, raw)) = indent.filter(|(size, _)| *size > 0) {
        push(&mut values, "indent", size.to_string(), raw);
    }
    if let Ok(style) = properties.get::<IndentStyle>() {
        let value = match style {
            IndentStyle::Tabs => "tabs",
            IndentStyle::Spaces => "spaces",
        };
        push(
            &mut values,
            "indent_type",
            value.into(),
            properties.get_raw::<IndentStyle>(),
        );
    }
    if let Ok(MaxLineLen::Value(width)) = properties.get::<MaxLineLen>()
        && width > 0
    {
        push(
            &mut values,
            "width",
            width.to_string(),
            properties.get_raw::<MaxLineLen>(),
        );
    }
    let endings = match properties.get::<EndOfLine>() {
        Ok(EndOfLine::Lf) => Some("unix"),
        Ok(EndOfLine::CrLf) => Some("windows"),
        _ => None,
    };
    if let Some(endings) = endings {
        push(
            &mut values,
            "line_endings",
            endings.into(),
            properties.get_raw::<EndOfLine>(),
        );
    }
    if let Ok(FinalNewline::Value(final_newline)) = properties.get::<FinalNewline>() {
        push(
            &mut values,
            "final_newline",
            final_newline.to_string(),
            properties.get_raw::<FinalNewline>(),
        );
    }
    if let Ok(TrimTrailingWs::Value(trim)) = properties.get::<TrimTrailingWs>() {
        push(
            &mut values,
            "trim_trailing_whitespace",
            trim.to_string(),
            properties.get_raw::<TrimTrailingWs>(),
        );
    }
    values
}

fn push(values: &mut Vec<Value>, key: &'static str, value: String, raw: &RawValue) {
    if let Some((source, line)) = raw.source() {
        values.push(Value {
            key,
            value,
            source: source.to_path_buf(),
            line,
        });
    }
}

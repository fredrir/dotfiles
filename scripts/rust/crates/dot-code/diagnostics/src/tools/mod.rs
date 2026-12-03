mod biome;
mod eslint;
mod gopls;
mod lua;
mod oxc;
mod python;
mod ruff;
mod rust_analyzer;
mod taplo;
mod tsgo;
mod yaml;

use std::ffi::OsString;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use dot_code_workspace::snippet::Diagnostic;
use serde_json::Value;

use crate::lsp::{Answer, Launch, Ready};
use crate::settings::Settings;
use crate::vscode::{Environment, Extensions};

pub struct Context<'a> {
    pub path: &'a Path,
    pub language: &'a str,
    pub root: &'a Path,
    pub settings: &'a Settings,
    pub extensions: &'a Extensions,
    pub environment: &'a Environment,
}

pub enum Plan {
    Lsp(Box<Launch>),
    Command(Run),
}

pub type Adjust = Box<dyn Fn(Diagnostic) -> Option<Diagnostic> + Send>;

pub struct Run {
    pub name: &'static str,
    pub program: PathBuf,
    pub args: Vec<OsString>,
    pub cwd: PathBuf,
    pub parse: fn(&[u8]) -> Result<Vec<Diagnostic>, String>,
    pub adjust: Option<Adjust>,
}

pub struct Tool {
    pub name: &'static str,
    pub extension: &'static str,
    pub languages: &'static [&'static str],
    pub plan: fn(&Context) -> Result<Option<Plan>, String>,
}

pub const TOOLS: &[Tool] = &[
    tsgo::TOOL,
    oxc::TOOL,
    biome::TOOL,
    eslint::TOOL,
    rust_analyzer::TOOL,
    gopls::TOOL,
    ruff::TOOL,
    python::TOOL,
    yaml::TOOL,
    taplo::TOOL,
    lua::TOOL,
];

pub fn extension_ids() -> Vec<&'static str> {
    TOOLS.iter().map(|tool| tool.extension).collect()
}

impl Context<'_> {
    pub fn bool(&self, key: &str) -> Option<bool> {
        self.settings.bool(key, self.language)
    }

    pub fn string(&self, key: &str) -> Option<String> {
        self.settings
            .string(key, self.language)
            .map(|value| substitute_text(value, self.root))
    }

    pub fn section(&self, key: &str) -> Value {
        let mut section = self.settings.section(key, self.language);
        substitute(&mut section, self.root);
        section
    }

    pub fn answer(&self) -> Answer {
        let settings = self.settings.clone();
        let language = self.language.to_owned();
        let root = self.root.to_path_buf();
        Box::new(move |section| {
            let mut value = match section {
                None | Some("") => settings.whole(&language),
                Some(section) if section.starts_with('[') => {
                    settings.language_flat(section.trim_matches(['[', ']']))
                }
                Some(section) => settings.section(section, &language),
            };
            substitute(&mut value, &root);
            value
        })
    }

    pub fn which(&self, name: &str) -> Option<PathBuf> {
        which::which_in(name, self.environment.path.as_ref(), self.root).ok()
    }

    pub fn node_bin(&self, name: &str) -> Option<PathBuf> {
        self.path
            .ancestors()
            .skip(1)
            .take_while(|directory| {
                directory.starts_with(self.root) || self.root.starts_with(directory)
            })
            .map(|directory| directory.join("node_modules/.bin").join(name))
            .find(|candidate| candidate.is_file())
    }

    pub fn nearest(&self, names: &[&str]) -> Option<PathBuf> {
        self.path
            .ancestors()
            .skip(1)
            .take_while(|directory| directory.starts_with(self.root))
            .find(|directory| names.iter().any(|name| directory.join(name).exists()))
            .map(Path::to_path_buf)
    }

    pub fn launch(&self, name: &'static str, program: PathBuf) -> Launch {
        Launch {
            name,
            program,
            args: Vec::new(),
            cwd: self.root.to_path_buf(),
            env: Vec::new(),
            root: self.root.to_path_buf(),
            language: self.language.to_owned(),
            initialization_options: Value::Null,
            settings: None,
            experimental: Value::Object(Default::default()),
            answer: self.answer(),
            save: false,
            ready: Ready::Settled,
            quiet: Duration::from_millis(400),
        }
    }
}

pub fn substitute(value: &mut Value, root: &Path) {
    match value {
        Value::String(text) => *text = substitute_text(text, root),
        Value::Array(items) => items.iter_mut().for_each(|item| substitute(item, root)),
        Value::Object(object) => object.values_mut().for_each(|item| substitute(item, root)),
        _ => {}
    }
}

fn substitute_text(text: &str, root: &Path) -> String {
    if !text.contains("${") {
        return text.to_owned();
    }
    let mut result = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find("${") {
        let Some(length) = rest[start..].find('}') else {
            break;
        };
        result.push_str(&rest[..start]);
        let name = &rest[start + 2..start + length];
        let replacement = match name {
            "workspaceFolder" | "workspaceRoot" => Some(root.display().to_string()),
            "workspaceFolderBasename" => root
                .file_name()
                .map(|name| name.to_string_lossy().into_owned()),
            "userHome" => std::env::home_dir().map(|home| home.display().to_string()),
            "pathSeparator" | "/" => Some("/".into()),
            _ => name
                .strip_prefix("env:")
                .map(|variable| std::env::var(variable).unwrap_or_default()),
        };
        match replacement {
            Some(replacement) => result.push_str(&replacement),
            None => result.push_str(&rest[start..=start + length]),
        }
        rest = &rest[start + length + 1..];
    }
    result.push_str(rest);
    result
}

pub fn resolve(path: &str, root: &Path) -> PathBuf {
    let path = Path::new(path);
    if path.is_absolute() {
        path.to_path_buf()
    } else {
        root.join(path)
    }
}

pub fn run_command(run: &Run, deadline: Instant) -> Result<Vec<Diagnostic>, String> {
    let mut child = Command::new(&run.program)
        .args(&run.args)
        .current_dir(&run.cwd)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|error| format!("{}: {error}", run.program.display()))?;
    let mut stdout = child.stdout.take().ok_or("no stdout")?;
    let reader = thread::spawn(move || {
        let mut output = Vec::new();
        stdout.read_to_end(&mut output).map(|_| output)
    });
    loop {
        if child
            .try_wait()
            .map_err(|error| error.to_string())?
            .is_some()
        {
            break;
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            return Err("timed out".into());
        }
        thread::sleep(Duration::from_millis(50));
    }
    let output = reader
        .join()
        .map_err(|_| "reader panicked".to_owned())?
        .map_err(|error| error.to_string())?;
    let parsed = (run.parse)(&output)?;
    Ok(match &run.adjust {
        Some(adjust) => parsed.into_iter().filter_map(adjust).collect(),
        None => parsed,
    })
}

#[cfg(test)]
#[path = "../../tests/unit/tools/mod_tests.rs"]
mod tests;

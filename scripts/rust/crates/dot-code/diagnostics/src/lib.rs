#![forbid(unsafe_code)]

mod bridge;
mod language;
mod lsp;
mod settings;
mod tools;
mod vscode;

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Duration, Instant};

use dot_code_workspace::snippet::{Diagnostic, Position};

use crate::lsp::Session;
use crate::tools::{Context, Plan, TOOLS};
use crate::vscode::Extensions;
pub use crate::vscode::{Environment, Workspace};

const HOVER_LIMIT: Duration = Duration::from_secs(5);

#[derive(Debug)]
pub struct Report {
    pub root: Option<PathBuf>,
    pub text: String,
    pub diagnostics: Vec<Diagnostic>,
    pub warnings: Vec<String>,
}

pub fn root(path: &Path, environment: &Environment) -> PathBuf {
    Workspace::guess(path, environment, &Default::default()).root
}

pub fn collect(
    path: &Path,
    environment: &Environment,
    timeout: Duration,
) -> Result<Report, String> {
    let mut warnings = Vec::new();
    match bridge::report(path, &environment.runtime) {
        Ok(Some(report)) => return Ok(report),
        Ok(None) => {}
        Err(warning) => warnings.push(warning),
    }
    let mut report = headless(path, environment, timeout)?;
    warnings.append(&mut report.warnings);
    report.warnings = warnings;
    Ok(report)
}

pub fn headless(
    path: &Path,
    environment: &Environment,
    timeout: Duration,
) -> Result<Report, String> {
    let text = fs::read_to_string(path).map_err(|error| format!("{}: {error}", path.display()))?;
    let extensions = Extensions::load(&environment.extensions);
    let workspace = Workspace::guess(
        path,
        environment,
        &extensions.defaults(&tools::extension_ids()),
    );
    let mut report = Report {
        root: Some(workspace.root.clone()),
        text,
        diagnostics: Vec::new(),
        warnings: Vec::new(),
    };
    let Some(language) = language::detect(path, &workspace.settings) else {
        return Ok(report);
    };
    let context = Context {
        path,
        language: &language,
        root: &workspace.root,
        settings: &workspace.settings,
        extensions: &extensions,
        environment,
    };
    let plans: Vec<(&str, Plan)> = TOOLS
        .iter()
        .filter(|tool| tool.languages.contains(&language.as_str()))
        .filter_map(|tool| match (tool.plan)(&context) {
            Ok(plan) => plan.map(|plan| (tool.name, plan)),
            Err(error) => {
                report.warnings.push(format!("{}: {error}", tool.name));
                None
            }
        })
        .collect();

    let deadline = Instant::now() + timeout;
    let text = &report.text;
    let outcomes: Vec<Outcome> = thread::scope(|scope| {
        let runs: Vec<_> = plans
            .into_iter()
            .map(|(name, plan)| (name, scope.spawn(move || run(plan, path, text, deadline))))
            .collect();
        runs.into_iter()
            .map(|(name, run)| {
                run.join()
                    .unwrap_or_else(|_| Outcome::failed(name, "crashed".into()))
            })
            .collect()
    });

    let mut sessions = Vec::new();
    for outcome in outcomes {
        report.diagnostics.extend(outcome.diagnostics);
        report.warnings.extend(outcome.warning);
        sessions.extend(outcome.session);
    }
    let positions = lsp::unique_positions(&report.diagnostics);
    let hover_deadline = Instant::now() + HOVER_LIMIT;
    let hovers: Vec<HashMap<Position, Vec<String>>> = thread::scope(|scope| {
        let asks: Vec<_> = sessions
            .iter_mut()
            .map(|session| scope.spawn(|| session.hovers(&positions, hover_deadline)))
            .collect();
        asks.into_iter()
            .map(|ask| ask.join().unwrap_or_default())
            .collect()
    });
    for diagnostic in &mut report.diagnostics {
        for found in &hovers {
            diagnostic.hover.extend(
                found
                    .get(&diagnostic.range.start)
                    .into_iter()
                    .flatten()
                    .cloned(),
            );
        }
    }
    thread::scope(|scope| {
        for session in sessions {
            scope.spawn(move || session.shutdown());
        }
    });
    Ok(report)
}

struct Outcome {
    session: Option<Session>,
    diagnostics: Vec<Diagnostic>,
    warning: Option<String>,
}

impl Outcome {
    fn failed(name: &str, error: String) -> Self {
        Self {
            session: None,
            diagnostics: Vec::new(),
            warning: Some(format!("{name}: {error}")),
        }
    }
}

fn run(plan: Plan, path: &Path, text: &str, deadline: Instant) -> Outcome {
    match plan {
        Plan::Command(command) => match tools::run_command(&command, deadline) {
            Ok(diagnostics) => Outcome {
                session: None,
                diagnostics,
                warning: None,
            },
            Err(error) => Outcome::failed(command.name, error),
        },
        Plan::Lsp(launch) => {
            let name = launch.name;
            match Session::start(*launch, path, text, deadline) {
                Ok(mut session) => {
                    let (diagnostics, timed_out) = session.diagnostics(deadline);
                    Outcome {
                        session: Some(session),
                        diagnostics,
                        warning: timed_out.then(|| format!("{name}: timed out")),
                    }
                }
                Err(error) => Outcome::failed(name, error),
            }
        }
    }
}

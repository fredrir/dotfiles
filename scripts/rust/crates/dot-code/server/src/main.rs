#![forbid(unsafe_code)]

mod cli;

use std::path::{self, Path};
use std::process::ExitCode;
use std::time::Duration;

use dot_code_diagnostics::{Environment, Report};
use dot_code_workspace::snippet::{self, Params};
use lsp_server::Connection;
use workstation::run;

use crate::cli::{Cli, Command, Markdown};

const PROGRAM: &str = "dot-code-server";

fn main() -> ExitCode {
    run(PROGRAM, |cli: Cli| match cli.command {
        Some(Command::Markdown(markdown)) => print_markdown(&markdown),
        None => serve(),
    })
}

fn serve() -> Result<ExitCode, String> {
    let (connection, threads) = Connection::stdio();
    let served = dot_code_server::run(&connection, dot_code_server::features());
    drop(connection);
    match served.and(threads.join().map_err(Into::into)) {
        Ok(()) => Ok(ExitCode::SUCCESS),
        Err(error) => Err(error.to_string()),
    }
}

fn print_markdown(markdown: &Markdown) -> Result<ExitCode, String> {
    let path = path::absolute(&markdown.file)
        .map_err(|error| format!("{}: {error}", markdown.file.display()))?;
    if !path.is_file() {
        return Err(format!("{}: file not found", markdown.file.display()));
    }
    let environment = Environment::from_process().ok_or("home directory not found")?;
    let report = if markdown.error {
        dot_code_diagnostics::collect(&path, &environment, Duration::from_secs(markdown.timeout))?
    } else {
        Report {
            root: Some(dot_code_diagnostics::root(&path, &environment)),
            text: read(&path)?,
            diagnostics: Vec::new(),
            warnings: Vec::new(),
        }
    };
    for warning in &report.warnings {
        eprintln!("{PROGRAM}: {warning}");
    }
    print!(
        "{}",
        snippet::markdown(&Params {
            path,
            root: report.root,
            text: report.text,
            diagnostics: report.diagnostics,
        })
    );
    Ok(ExitCode::SUCCESS)
}

fn read(path: &Path) -> Result<String, String> {
    std::fs::read_to_string(path).map_err(|error| format!("{}: {error}", path.display()))
}

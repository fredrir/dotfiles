use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

#[cfg(target_vendor = "apple")]
mod bulk;
#[cfg(target_vendor = "apple")]
mod bulk_decode;
mod format;
mod ignore;
mod lines;
mod tree;
mod walk;

use clap::{Parser, ValueHint};
use workstation::text::counted;
use workstation::{Completable, Completions, path};

use crate::format::{plain_value, print_table, stdout_is_styled};
use crate::ignore::Ignore;
use crate::tree::{Measure, Options, Walked, sort_rows};
use crate::walk::{device, directory_bytes, measure_file_target, walk_directory};

const PROGRAM: &str = "size";

fn parse_limit(raw: &str) -> Result<usize, String> {
    let depth: usize = raw.parse().map_err(|_| format!("invalid depth: {raw}"))?;
    if depth == 0 {
        return Err("depth must be at least 1".to_string());
    }
    Ok(depth)
}

#[derive(Parser)]
#[command(version, about = "Sizes and line counts for files and directories")]
struct Cli {
    #[arg(value_hint = ValueHint::AnyPath)]
    target: Option<PathBuf>,

    #[arg(short = 'r')]
    list: bool,

    #[arg(short = 'R')]
    recursive: bool,

    #[arg(short = 'l', long = "lines")]
    lines: bool,

    #[arg(short = 'A', long = "apparent", conflicts_with = "lines")]
    apparent: bool,

    #[arg(
        short = 'L',
        long = "limit",
        value_name = "DEPTH",
        requires = "recursive",
        value_parser = parse_limit,
    )]
    limit: Option<usize>,

    #[arg(short = 'a', long = "all")]
    all: bool,

    #[arg(short = 'i', long = "ignore", value_name = "PATTERN")]
    ignore: Vec<String>,

    #[arg(short = 'x', long = "one-file-system")]
    one_file_system: bool,

    #[command(flatten)]
    completions: Completions,
}

impl Completable for Cli {
    fn completions(&self) -> &Completions {
        &self.completions
    }
}

fn main() -> ExitCode {
    workstation::run(PROGRAM, run)
}

fn run(cli: Cli) -> Result<ExitCode, String> {
    let named_target = cli.target.is_some();
    let raw_target = cli.target.unwrap_or_else(|| PathBuf::from("."));
    let (target, metadata) = resolve_target(raw_target)?;

    let listing = cli.list || cli.recursive || !named_target;
    let display_depth = if cli.recursive {
        cli.limit.unwrap_or(usize::MAX)
    } else if listing {
        1
    } else {
        0
    };
    let styled = listing && stdout_is_styled();
    let options = Options {
        lines: cli.lines,
        all: cli.all,
        apparent: cli.apparent,
        display_depth,
        ignore: Ignore::new(&cli.ignore),
        device: cli.one_file_system.then(|| device(&metadata)),
        need_exec: styled,
    };

    if !metadata.is_dir() {
        if cli.list || cli.recursive {
            return Err(format!("not a directory: {}", target.display()));
        }
        let measure = measure_file_target(&target, &metadata, &options);
        if !write_line(&plain_value(measure, cli.lines))? {
            return Ok(ExitCode::SUCCESS);
        }
        return Ok(done(measure));
    }

    let Walked {
        measure: mut total,
        mut rows,
    } = walk(&options, &target);
    total.bytes += directory_bytes(&metadata, &options);

    if !listing {
        if !write_line(&plain_value(total, cli.lines))? {
            return Ok(ExitCode::SUCCESS);
        }
        return Ok(done(total));
    }

    sort_rows(&mut rows, cli.lines);
    if let Err(error) = print_table(&rows, total, cli.lines, styled) {
        if error.kind() == io::ErrorKind::BrokenPipe {
            return Ok(ExitCode::SUCCESS);
        }
        return Err(error.to_string());
    }
    Ok(done(total))
}

fn write_line(text: &str) -> Result<bool, String> {
    let mut stdout = io::stdout().lock();
    match writeln!(stdout, "{text}") {
        Ok(()) => Ok(true),
        Err(error) if error.kind() == io::ErrorKind::BrokenPipe => Ok(false),
        Err(error) => Err(error.to_string()),
    }
}

fn walk(options: &Options, target: &Path) -> Walked {
    #[cfg(target_vendor = "apple")]
    if let Some(walked) = bulk::walk(options, target) {
        return walked;
    }
    walk_directory(options, target)
}

fn done(measure: Measure) -> ExitCode {
    let mut stderr = io::stderr().lock();
    if measure.dataless > 0 {
        let _ = writeln!(
            stderr,
            "{PROGRAM}: {} skipped (dataless)",
            counted(measure.dataless, "file", "files")
        );
    }
    if measure.unreadable > 0 {
        let _ = writeln!(
            stderr,
            "{PROGRAM}: {} could not be read",
            counted(measure.unreadable, "entry", "entries")
        );
        return ExitCode::from(1);
    }
    ExitCode::SUCCESS
}

fn resolve_target(target: PathBuf) -> Result<(PathBuf, fs::Metadata), String> {
    match fs::metadata(&target) {
        Ok(metadata) => return Ok((target, metadata)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            if let Ok(symlink_meta) = fs::symlink_metadata(&target) {
                return Ok((target, symlink_meta));
            }
        }
        Err(error) => return Err(format!("{}: {error}", target.display())),
    }

    let resolved = resolve_prefix(&target)?;
    match fs::metadata(&resolved) {
        Ok(metadata) => Ok((resolved, metadata)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            let symlink_meta = fs::symlink_metadata(&resolved)
                .map_err(|err| format!("{}: {err}", resolved.display()))?;
            Ok((resolved, symlink_meta))
        }
        Err(error) => Err(format!("{}: {error}", resolved.display())),
    }
}

#[cfg(test)]
fn resolve(target: PathBuf) -> Result<PathBuf, String> {
    match fs::symlink_metadata(&target) {
        Ok(_) => return Ok(target),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(format!("{}: {error}", target.display())),
    }
    resolve_prefix(&target)
}

fn resolve_prefix(target: &Path) -> Result<PathBuf, String> {
    let raw_bytes = target.as_os_str().as_encoded_bytes();
    let wants_dir = raw_bytes.len() > 1 && raw_bytes.ends_with(b"/");
    let parent = match target.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent.to_path_buf(),
        _ => PathBuf::from("."),
    };
    let Some(stem) = target.file_name() else {
        return Err(format!("no such file or directory: {}", target.display()));
    };
    let stem_bytes = stem.as_encoded_bytes();
    if stem_bytes.is_empty() {
        return Err(format!("no such file or directory: {}", target.display()));
    }
    let include_hidden = path::hidden(stem);

    let mut matches: Vec<PathBuf> = Vec::new();
    if let Ok(entries) = fs::read_dir(&parent) {
        for entry in entries.flatten() {
            let name = entry.file_name();
            if !include_hidden && path::hidden(&name) {
                continue;
            }
            if !name.as_encoded_bytes().starts_with(stem_bytes) {
                continue;
            }
            let candidate = if parent == Path::new(".") {
                PathBuf::from(&name)
            } else {
                parent.join(&name)
            };
            if wants_dir && !fs::metadata(&candidate).is_ok_and(|meta| meta.is_dir()) {
                continue;
            }
            matches.push(candidate);
        }
    }

    match matches.as_slice() {
        [only] => {
            let _ = writeln!(
                io::stderr().lock(),
                "{PROGRAM}: {} -> {}",
                target.display(),
                only.display()
            );
            Ok(only.clone())
        }
        [] => Err(format!("no such file or directory: {}", target.display())),
        _ => Err(format!(
            "no such file or directory: {} ({} entries match that prefix)",
            target.display(),
            matches.len()
        )),
    }
}

#[cfg(test)]
#[path = "../tests/unit/main_tests.rs"]
mod tests;

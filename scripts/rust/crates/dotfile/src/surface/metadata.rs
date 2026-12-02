use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::Duration;

use crate::context::Context;
use clap::CommandFactory;

pub use workstation::surface::{Command, Completion, Param};

pub fn native() -> Command {
    let mut command = crate::cli::Cli::command();
    command.build();
    let mut tree = workstation::surface::from_clap(&command, vec!["dotfile".into()]);
    customize(&mut tree);
    tree.children.push(Command {
        path: vec!["dotfile".into(), "format".into()],
        help: "Format configured files".into(),
        delegate: Some("dotfmt".into()),
        ..Default::default()
    });
    tree
}

fn customize(command: &mut Command) {
    let label = command.label();
    for parameter in &mut command.params {
        let key = if parameter.kind == "option" {
            parameter.flag()
        } else {
            &parameter.name
        };
        let source = match key {
            "profile" if label.starts_with("dotfile theme") => Some("theme-profiles"),
            "profile" => Some("profiles"),
            "scope" if label.starts_with("dotfile theme") => Some("theme-scopes"),
            "--to" => Some("hosts"),
            "--pkg" if label.starts_with("dotfile dev") => Some("dev-packages"),
            "--lang" if label.starts_with("dotfile dev") => Some("dev-languages"),
            "--pkg" => Some("packages"),
            "label" if label.starts_with("dotfile secret") => Some("recipients"),
            "path" if label == "dotfile remove" => Some("tracked"),
            "path" if label == "dotfile secret edit" => Some("secrets"),
            "path" if label == "dotfile system diff" => Some("system-files"),
            _ => None,
        };
        if let Some(source) = source {
            parameter.completion = Some(Completion::Call {
                source: source.into(),
            });
        } else if key == "--override" {
            parameter.completion = Some(Completion::Pair {
                groups: "override-groups".into(),
                names: "override-names".into(),
            });
        } else if key == "--using" {
            parameter.completion = Some(Completion::Files {
                pattern: "*.txt".into(),
            });
        } else if key == "--group" {
            parameter.choices = crate::artifacts::packages::DEFAULT_GROUPS
                .iter()
                .map(|group| group.to_string())
                .collect();
        } else if matches!(key, "path" | "paths") && parameter.completion.is_none() {
            parameter.completion = Some(Completion::Files {
                pattern: String::new(),
            });
        }
    }
    for child in &mut command.children {
        customize(child);
    }
}

fn resolver(context: &Context) -> workstation::native::Resolver {
    workstation::native::Resolver {
        root: context.root.clone(),
        home: context.home.clone(),
        current_exe: std::env::current_exe().ok().filter(|path| {
            path.starts_with(&context.root) || path.starts_with(context.home.join("dotfiles/.bin"))
        }),
        manifest: context.env("DOTFILE_DEV_BUILD_MANIFEST").map(PathBuf::from),
    }
}

pub fn external_many(
    context: &Context,
    programs: &[String],
) -> Result<BTreeMap<String, Command>, String> {
    let binaries = resolver(context)
        .resolve_many(programs)?
        .into_iter()
        .collect::<Vec<_>>();
    if binaries.is_empty() {
        return Ok(BTreeMap::new());
    }
    let workers = std::thread::available_parallelism()
        .map_or(1, usize::from)
        .min(4);
    let chunk_size = binaries.len().div_ceil(workers);
    std::thread::scope(|scope| {
        let handles = binaries
            .chunks(chunk_size)
            .map(|chunk| {
                scope.spawn(move || {
                    chunk
                        .iter()
                        .map(|(name, binary)| {
                            external_at(context, name, binary).map(|tree| (name.clone(), tree))
                        })
                        .collect::<Result<Vec<_>, String>>()
                })
            })
            .collect::<Vec<_>>();
        let mut trees = BTreeMap::new();
        for handle in handles {
            for (name, tree) in handle
                .join()
                .map_err(|_| "command metadata worker failed".to_string())??
            {
                if let Some(tree) = tree {
                    trees.insert(name, tree);
                }
            }
        }
        Ok(trees)
    })
}

fn external_at(
    context: &Context,
    program: &str,
    binary: &std::path::Path,
) -> Result<Option<Command>, String> {
    let output = crate::process::output(
        context.command(binary).arg("--command-dump"),
        hostkit::process::CaptureLimits::default(),
        Duration::from_secs(5),
    )
    .map_err(|e| format!("{program}: {e}"))?;
    if !output.status.success() {
        return Ok(None);
    }
    if output.stdout_truncated {
        return Err(format!("{program}: command metadata exceeds limit"));
    }
    parse_dump(&String::from_utf8_lossy(&output.stdout), program).map(Some)
}

fn parse_dump(text: &str, program: &str) -> Result<Command, String> {
    let mut document: workstation::surface::Document =
        serde_json::from_str(text).map_err(|error| format!("{program}: {error}"))?;
    if document.version != workstation::surface::VERSION {
        return Err(format!(
            "{program}: unsupported command schema version {}",
            document.version
        ));
    }
    fn rename(command: &mut Command, program: &str) {
        if let Some(root) = command.path.first_mut() {
            *root = program.into();
        }
        for child in &mut command.children {
            rename(child, program);
        }
    }
    rename(&mut document.command, program);
    Ok(document.command)
}

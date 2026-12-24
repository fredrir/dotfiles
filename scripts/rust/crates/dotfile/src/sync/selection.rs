use std::ffi::OsString;
use std::io::IsTerminal;

use clap::CommandFactory;

use crate::cli::SyncCli;
use crate::context::Context;

pub fn normalize(arguments: Vec<OsString>) -> Vec<OsString> {
    let flags: Vec<String> = SyncCli::command()
        .get_arguments()
        .flat_map(|argument| {
            argument
                .get_long()
                .into_iter()
                .chain(argument.get_all_aliases().into_iter().flatten())
                .map(|long| format!("--{long}"))
                .collect::<Vec<_>>()
        })
        .chain(["--help".to_string(), "--version".to_string()])
        .collect();
    let mut normalized = Vec::with_capacity(arguments.len());
    for argument in arguments {
        if argument == "--" {
            continue;
        }
        let host = argument.to_str().is_some_and(|text| {
            text.starts_with("--") && !text.contains('=') && !flags.iter().any(|f| f == text)
        });
        if host {
            let text = argument.to_str().unwrap_or_default();
            normalized.push(OsString::from(text.trim_start_matches('-')));
        } else {
            normalized.push(argument);
        }
    }
    normalized
}

pub fn identity(context: &Context, dry_run: bool) -> Result<(), String> {
    use crate::secret::identity;
    if dry_run
        || !interactive()
        || !identity::available(context)
        || identity::default_path(context).symlink_metadata().is_ok()
    {
        return Ok(());
    }
    match identity::install(context) {
        Ok(Some(path)) => println!("wrote this machine's age key to {}", path.display()),
        Ok(None) => {}
        Err(error) if crate::cancel::requested() => return Err(error),
        Err(error) => eprintln!("dotfile: {error}"),
    }
    Ok(())
}

fn interactive() -> bool {
    std::io::stdin().is_terminal() && std::io::stdout().is_terminal()
}

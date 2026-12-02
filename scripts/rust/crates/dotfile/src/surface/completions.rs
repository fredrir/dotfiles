use std::path::Path;

use super::metadata;
use clap_complete::Shell;

pub fn emit(shell: Shell) -> Result<(), String> {
    if shell != Shell::Zsh {
        return Err(format!("no {shell} completions; available: zsh"));
    }
    print!("{}", script(&metadata::native()));
    Ok(())
}
pub fn write_all(directory: &Path) -> Result<usize, String> {
    let body = script(&metadata::native());
    crate::fs::write_generated(&directory.join("tools-completion.zsh"), body.as_bytes())?;
    Ok(1)
}

pub use workstation::surface::zsh::script;

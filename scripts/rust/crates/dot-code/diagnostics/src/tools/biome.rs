use std::fs;
use std::path::{Path, PathBuf};

use dot_code_workspace::snippet::{Diagnostic, Position, Range, Severity};
use serde_json::Value;

use super::{Context, Plan, Run, Tool, resolve};

pub const TOOL: Tool = Tool {
    name: "biome",
    extension: "biomejs.biome",
    languages: &[
        "javascript",
        "javascriptreact",
        "typescript",
        "typescriptreact",
        "json",
        "jsonc",
        "css",
        "graphql",
    ],
    plan,
};

fn plan(context: &Context) -> Result<Option<Plan>, String> {
    if context.extensions.get(TOOL.extension).is_none()
        || context.bool("biome.enabled") == Some(false)
    {
        return Ok(None);
    }
    let configured_project = context.path.ancestors().any(|directory| {
        ["biome.json", "biome.jsonc"]
            .iter()
            .any(|name| directory.join(name).is_file())
    });
    if context.bool("biome.requireConfiguration") == Some(true) && !configured_project {
        return Ok(None);
    }
    let program = configured(context)
        .or_else(|| {
            context
                .path
                .ancestors()
                .skip(1)
                .find_map(|directory| cli(&directory.join("node_modules")))
        })
        .or_else(|| {
            cli(&context
                .environment
                .home
                .join(".bun/install/global/node_modules"))
        })
        .or_else(|| {
            let npm = context.which("npm")?.canonicalize().ok()?;
            npm.ancestors()
                .map(|directory| directory.join("lib/node_modules"))
                .find_map(|modules| cli(&modules))
        })
        .or_else(|| context.which("biome"));
    let Some(program) = program else {
        return Ok(None);
    };
    Ok(Some(Plan::Command(Run {
        name: TOOL.name,
        program,
        args: vec![
            "lint".into(),
            "--reporter=rdjson".into(),
            "--no-errors-on-unmatched".into(),
            context.path.as_os_str().to_owned(),
        ],
        cwd: context.root.to_path_buf(),
        parse,
        adjust: None,
    })))
}

fn parse(output: &[u8]) -> Result<Vec<Diagnostic>, String> {
    if output.iter().all(u8::is_ascii_whitespace) {
        return Ok(Vec::new());
    }
    let report: Value =
        serde_json::from_slice(output).map_err(|error| format!("unreadable output: {error}"))?;
    Ok(report["diagnostics"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|diagnostic| {
            let severity = match diagnostic["severity"].as_str()? {
                "ERROR" => Severity::Error,
                "WARNING" => Severity::Warning,
                _ => return None,
            };
            let range = &diagnostic["location"]["range"];
            let position = |point: &Value| {
                Some(Position {
                    line: u32::try_from(point["line"].as_u64()?.saturating_sub(1)).ok()?,
                    character: u32::try_from(point["column"].as_u64()?.saturating_sub(1)).ok()?,
                })
            };
            let start = position(&range["start"])?;
            Some(Diagnostic {
                severity,
                range: Range {
                    start,
                    end: position(&range["end"]).unwrap_or(start),
                },
                message: diagnostic["message"].as_str()?.to_owned(),
                source: Some("biome".into()),
                code: diagnostic["code"]["value"].as_str().map(str::to_owned),
                href: diagnostic["code"]["url"].as_str().map(str::to_owned),
                hover: Vec::new(),
            })
        })
        .collect())
}

fn configured(context: &Context) -> Option<PathBuf> {
    let platform = format!("{}-{}", platform(), arch());
    let setting = context
        .settings
        .get("biome.lsp.bin", context.language)
        .or_else(|| context.settings.get("biome.lspBin", context.language))?;
    let path = match setting {
        Value::String(path) if !path.is_empty() => path.clone(),
        Value::Object(per_platform) => per_platform.get(&platform)?.as_str()?.to_owned(),
        _ => return None,
    };
    Some(resolve(&path, context.root))
}

fn cli(modules: &Path) -> Option<PathBuf> {
    fs::read_dir(modules.join("@biomejs"))
        .ok()?
        .flatten()
        .filter(|entry| entry.file_name().to_string_lossy().starts_with("cli-"))
        .map(|entry| entry.path().join("biome"))
        .find(|binary| binary.is_file())
}

fn platform() -> &'static str {
    match std::env::consts::OS {
        "macos" => "darwin",
        "windows" => "win32",
        os => os,
    }
}

fn arch() -> &'static str {
    match std::env::consts::ARCH {
        "aarch64" => "arm64",
        "x86_64" => "x64",
        arch => arch,
    }
}

#[cfg(test)]
#[path = "../../tests/unit/tools/biome_tests.rs"]
mod tests;

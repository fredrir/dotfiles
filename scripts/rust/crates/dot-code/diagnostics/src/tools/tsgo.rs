use std::fs;
use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use super::{Context, Plan, Tool, resolve};

pub const TOOL: Tool = Tool {
    name: "tsgo",
    extension: "typescriptteam.native-preview",
    languages: &[
        "typescript",
        "typescriptreact",
        "javascript",
        "javascriptreact",
    ],
    plan,
};

const SECTIONS: [&str; 3] = ["javascript", "typescript", "js/ts"];

fn plan(context: &Context) -> Result<Option<Plan>, String> {
    let Some(extension) = context.extensions.get(TOOL.extension) else {
        return Ok(None);
    };
    let tsgo = [
        "js/ts.experimental.useTsgo",
        "typescript.experimental.useTsgo",
    ]
    .iter()
    .any(|key| context.bool(key) == Some(true));
    if !tsgo {
        return Ok(None);
    }
    let program = [
        "js/ts.tsdk.path",
        "typescript.tsdk",
        "typescript.native-preview.tsdk",
    ]
    .iter()
    .filter_map(|key| context.string(key))
    .find_map(|tsdk| native_compiler(&resolve(&tsdk, context.root)))
    .or_else(|| native_compiler(&extension.path.join("node_modules/typescript")))
    .ok_or("native compiler not found")?;

    let merged = merged(context);
    if merged["validate"]["enabled"] == Value::Bool(false) {
        return Ok(None);
    }
    let mut launch = context.launch(TOOL.name, program);
    launch.args = vec!["--lsp".into(), "--stdio".into()];
    if let Some(limit) = context.string("js/ts.server.goMemLimit") {
        launch.env.push(("GOMEMLIMIT".into(), limit.into()));
    }
    launch.initialization_options = json!({ "enableTelemetry": false });
    launch.settings = Some(json!({ "js/ts": merged, "typescript": merged, "javascript": merged }));
    let editor = context.section("editor");
    launch.answer = Box::new(move |section| match section {
        Some("editor") => editor.clone(),
        _ => merged.clone(),
    });
    Ok(Some(Plan::Lsp(Box::new(launch))))
}

fn merged(context: &Context) -> Value {
    let mut merged =
        json!({ "validate": { "enabled": true }, "reportStyleChecksAsWarnings": true });
    for section in SECTIONS {
        let Value::Object(mut values) = context.section(section) else {
            continue;
        };
        for (legacy, current) in [("validate", "enable"), ("format", "enable")] {
            if let Some(Value::Object(group)) = values.get_mut(legacy)
                && let Some(enabled) = group.remove(current)
            {
                group.insert(format!("{current}d"), enabled);
            }
        }
        if let Value::Object(target) = &mut merged {
            for (key, value) in values {
                match (target.get_mut(&key), value) {
                    (Some(Value::Object(existing)), Value::Object(value)) => existing.extend(value),
                    (_, value) => {
                        target.insert(key, value);
                    }
                }
            }
        }
    }
    merged
}

fn native_compiler(tsdk: &Path) -> Option<PathBuf> {
    let tsdk = tsdk.canonicalize().ok()?;
    let package = [tsdk.as_path(), tsdk.parent()?]
        .into_iter()
        .find(|directory| directory.join("package.json").is_file())?;
    if package.join("lib/tsserver.js").is_file() {
        return None;
    }
    package.ancestors().find_map(|directory| {
        let modules = if directory.ends_with("node_modules") {
            directory.to_path_buf()
        } else {
            directory.join("node_modules")
        };
        fs::read_dir(modules.join("@typescript"))
            .ok()?
            .flatten()
            .filter(|entry| {
                entry
                    .file_name()
                    .to_string_lossy()
                    .starts_with("typescript-")
            })
            .map(|entry| entry.path().join("lib/tsc"))
            .find(|binary| binary.is_file())
    })
}

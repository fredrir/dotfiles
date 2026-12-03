use std::time::Duration;

use serde_json::json;

use super::{Context, Plan, Tool};

pub const TOOL: Tool = Tool {
    name: "yaml",
    extension: "redhat.vscode-yaml",
    languages: &["yaml"],
    plan,
};

fn plan(context: &Context) -> Result<Option<Plan>, String> {
    let Some(extension) = context.extensions.get(TOOL.extension) else {
        return Ok(None);
    };
    if context.bool("yaml.validate") == Some(false) {
        return Ok(None);
    }
    let server = extension
        .file("dist/languageserver.js")
        .ok_or("server not found")?;
    let node = context.which("node").ok_or("node not found")?;
    let mut launch = context.launch(TOOL.name, node);
    launch.args = vec![server.into_os_string(), "--stdio".into()];
    launch.initialization_options = json!({ "l10nPath": extension.path.join("dist/l10n") });
    launch.quiet = Duration::from_millis(750);
    Ok(Some(Plan::Lsp(Box::new(launch))))
}

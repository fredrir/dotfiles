use std::time::Duration;

use serde_json::json;

use super::{Context, Plan, Tool, resolve};
use crate::lsp::Ready;

pub const TOOL: Tool = Tool {
    name: "lua-language-server",
    extension: "sumneko.lua",
    languages: &["lua"],
    plan,
};

fn plan(context: &Context) -> Result<Option<Plan>, String> {
    let Some(extension) = context.extensions.get(TOOL.extension) else {
        return Ok(None);
    };
    let program = context
        .string("Lua.misc.executablePath")
        .map(|path| resolve(&path, context.root))
        .or_else(|| extension.file("server/bin/lua-language-server"))
        .ok_or("server not found")?;
    let mut launch = context.launch(TOOL.name, program);
    launch.cwd = extension.path.join("server");
    launch.args = context
        .section("Lua.misc.parameters")
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|argument| argument.as_str().map(Into::into))
        .collect();
    launch.initialization_options = json!({
        "changeConfiguration": false,
        "statusBar": true,
        "trustByClient": true,
        "storagePath": context.environment.user.join("globalStorage").join(TOOL.extension),
    });
    launch.ready = Ready::StatusIdle;
    launch.quiet = Duration::from_millis(1000);
    Ok(Some(Plan::Lsp(Box::new(launch))))
}

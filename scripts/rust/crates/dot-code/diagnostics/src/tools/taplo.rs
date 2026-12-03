use serde_json::json;

use super::{Context, Plan, Tool, resolve};

pub const TOOL: Tool = Tool {
    name: "taplo",
    extension: "tamasfe.even-better-toml",
    languages: &["toml"],
    plan,
};

fn plan(context: &Context) -> Result<Option<Plan>, String> {
    if context.extensions.get(TOOL.extension).is_none() {
        return Ok(None);
    }
    let program = context
        .string("evenBetterToml.taplo.path")
        .map(|path| resolve(&path, context.root))
        .or_else(|| context.which("taplo"))
        .ok_or("taplo not found")?;
    let mut launch = context.launch(TOOL.name, program);
    launch.args = ["lsp", "stdio"].map(Into::into).into();
    launch.args.extend(
        context
            .section("evenBetterToml.taplo.extraArgs")
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|argument| argument.as_str().map(Into::into)),
    );
    if let Some(variables) = context
        .section("evenBetterToml.taplo.environment")
        .as_object()
    {
        launch.env.extend(
            variables
                .iter()
                .filter_map(|(key, value)| Some((key.into(), value.as_str()?.into()))),
        );
    }
    launch.initialization_options = json!({
        "configurationSection": "evenBetterToml",
        "cachePath": context.environment.user.join("globalStorage").join(TOOL.extension),
    });
    Ok(Some(Plan::Lsp(Box::new(launch))))
}

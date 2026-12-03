use std::path::PathBuf;
use std::time::Duration;

use super::{Context, Plan, Tool};

pub const TOOL: Tool = Tool {
    name: "gopls",
    extension: "golang.go",
    languages: &["go"],
    plan,
};

fn plan(context: &Context) -> Result<Option<Plan>, String> {
    if context.extensions.get(TOOL.extension).is_none()
        || context.bool("go.useLanguageServer") == Some(false)
    {
        return Ok(None);
    }
    let alternate = context
        .string("go.alternateTools.gopls")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute());
    let gopath = std::env::var_os("GOPATH")
        .map(PathBuf::from)
        .unwrap_or_else(|| context.environment.home.join("go"));
    let program = alternate
        .into_iter()
        .chain(std::env::var_os("GOBIN").map(PathBuf::from))
        .chain(
            context
                .string("go.toolsGopath")
                .map(|path| PathBuf::from(path).join("bin")),
        )
        .chain([gopath.join("bin")])
        .map(|directory| {
            if directory.ends_with("gopls") {
                directory
            } else {
                directory.join("gopls")
            }
        })
        .find(|candidate| candidate.is_file())
        .or_else(|| context.which("gopls"))
        .ok_or("gopls not found")?;

    let mut launch = context.launch(TOOL.name, program);
    launch.args = strings(&context.section("go.languageServerFlags"));
    if let Some(variables) = context.section("go.toolsEnvVars").as_object() {
        launch.env.extend(
            variables
                .iter()
                .filter_map(|(key, value)| Some((key.into(), value.as_str()?.into()))),
        );
    }
    launch.initialization_options = context.section("gopls");
    launch.quiet = Duration::from_millis(1000);
    Ok(Some(Plan::Lsp(Box::new(launch))))
}

fn strings(value: &serde_json::Value) -> Vec<std::ffi::OsString> {
    value
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|item| item.as_str().map(Into::into))
        .collect()
}

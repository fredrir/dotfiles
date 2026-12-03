use serde_json::{Value, json};

use super::{Context, Plan, Tool};
use crate::lsp::Ready;

pub const TOOL: Tool = Tool {
    name: "rust-analyzer",
    extension: "rust-lang.rust-analyzer",
    languages: &["rust"],
    plan,
};

fn plan(context: &Context) -> Result<Option<Plan>, String> {
    let Some(extension) = context.extensions.get(TOOL.extension) else {
        return Ok(None);
    };
    let program = context
        .string("rust-analyzer.server.path")
        .map(|path| match path.strip_prefix("~/") {
            Some(relative) => context.environment.home.join(relative),
            None => path.into(),
        })
        .or_else(|| extension.file("server/rust-analyzer"))
        .ok_or("server not found")?;

    let mut options = context.section("rust-analyzer");
    let linked = options["linkedProjects"]
        .as_array()
        .is_some_and(|projects| !projects.is_empty());
    if !linked
        && !context.root.join("Cargo.toml").is_file()
        && let Some(manifest) = context.nearest(&["Cargo.toml"])
        && let Value::Object(object) = &mut options
    {
        object.insert(
            "linkedProjects".into(),
            json!([manifest.join("Cargo.toml")]),
        );
    }
    let check_on_save = options["checkOnSave"].as_bool().unwrap_or(true);

    let mut launch = context.launch(TOOL.name, program);
    if let Some(extra) = options["server"]["extraEnv"].as_object() {
        launch.env.extend(
            extra
                .iter()
                .filter_map(|(key, value)| Some((key.into(), value.as_str()?.into()))),
        );
    }
    launch.experimental = json!({ "serverStatusNotification": true });
    launch.initialization_options = options.clone();
    launch.answer = Box::new(move |section| match section {
        Some("rust-analyzer") => options.clone(),
        _ => Value::Null,
    });
    launch.save = check_on_save;
    launch.ready = Ready::Quiescent {
        flycheck: check_on_save,
    };
    Ok(Some(Plan::Lsp(Box::new(launch))))
}

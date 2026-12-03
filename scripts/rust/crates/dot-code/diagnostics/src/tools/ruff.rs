use serde_json::{Value, json};

use super::{Context, Plan, Tool, resolve};
use crate::lsp::file_uri;

pub const TOOL: Tool = Tool {
    name: "ruff",
    extension: "charliermarsh.ruff",
    languages: &["python"],
    plan,
};

fn plan(context: &Context) -> Result<Option<Plan>, String> {
    let Some(extension) = context.extensions.get(TOOL.extension) else {
        return Ok(None);
    };
    if context.bool("ruff.enable") == Some(false) {
        return Ok(None);
    }
    let bundled = extension.file("bundled/libs/bin/ruff");
    let configured = context
        .section("ruff.path")
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(|path| resolve(path, context.root))
        .find(|path| path.is_file());
    let program = if context.string("ruff.importStrategy").as_deref() == Some("useBundled") {
        configured.or(bundled)
    } else {
        configured
            .or_else(|| {
                super::python::venv(context)
                    .map(|venv| venv.join("bin/ruff"))
                    .filter(|ruff| ruff.is_file())
            })
            .or_else(|| context.which("ruff"))
            .or(bundled)
    }
    .ok_or("ruff not found")?;

    let mut settings = context.section("ruff");
    if let Value::Object(object) = &mut settings {
        object.insert("cwd".into(), json!(context.root));
        object.insert("workspace".into(), json!(file_uri(context.root)?));
        object.insert("enable".into(), json!(true));
    }
    let mut launch = context.launch(TOOL.name, program);
    launch.args = vec!["server".into()];
    launch.initialization_options =
        json!({ "settings": [settings.clone()], "globalSettings": settings });
    Ok(Some(Plan::Lsp(Box::new(launch))))
}

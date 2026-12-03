use std::path::Path;

use serde_json::{Map, Value, json};

use super::{Context, Plan, Tool, resolve};
use crate::lsp::file_uri;

pub const TOOL: Tool = Tool {
    name: "oxlint",
    extension: "oxc.oxc-vscode",
    languages: &[
        "typescript",
        "typescriptreact",
        "javascript",
        "javascriptreact",
    ],
    plan,
};

const CONFIGS: [&str; 4] = [
    ".oxlintrc.json",
    ".oxlintrc.jsonc",
    "oxlint.config.ts",
    "oxlint.config.mts",
];

fn plan(context: &Context) -> Result<Option<Plan>, String> {
    if context.extensions.get(TOOL.extension).is_none() || !enabled(context) {
        return Ok(None);
    }
    if context.bool("oxc.requireConfig") == Some(true) && context.nearest(&CONFIGS).is_none() {
        return Ok(None);
    }
    let configured = context
        .string("oxc.path.oxlint")
        .or_else(|| context.string("oxc.path.server"))
        .map(|path| resolve(&path, context.root));
    let Some(binary) = configured
        .or_else(|| context.node_bin("oxlint"))
        .or_else(|| context.which("oxlint"))
    else {
        return Ok(None);
    };

    let (program, mut args) = if runs_on_node(&binary) {
        let node = context
            .string("oxc.path.node")
            .map(Into::into)
            .or_else(|| context.which("node"))
            .ok_or("node not found")?;
        (node, vec![binary.into_os_string()])
    } else {
        (binary, Vec::new())
    };
    args.push("--lsp".into());

    let options = options(context);
    let mut launch = context.launch(TOOL.name, program);
    launch.args = args;
    launch.env.push(("NO_COLOR".into(), "1".into()));
    if let Some(tsgolint) = context.string("oxc.path.tsgolint") {
        launch.env.push((
            "OXLINT_TSGOLINT_PATH".into(),
            resolve(&tsgolint, context.root).into(),
        ));
    }
    launch.initialization_options =
        json!([{ "workspaceUri": file_uri(context.root)?, "options": options }]);
    launch.answer = Box::new(move |section| match section {
        Some("oxc_language_server") => options.clone(),
        _ => Value::Null,
    });
    Ok(Some(Plan::Lsp(Box::new(launch))))
}

fn enabled(context: &Context) -> bool {
    let enable = match context.settings.get("oxc.enable", context.language) {
        Some(Value::Bool(enabled)) => *enabled,
        _ => true,
    };
    enable && context.bool("oxc.enable.oxlint") != Some(false)
}

fn runs_on_node(binary: &Path) -> bool {
    binary.extension().is_some_and(|extension| {
        ["js", "cjs", "mjs"]
            .iter()
            .any(|candidate| extension == *candidate)
    }) || binary.ends_with("oxlint/bin/oxlint")
}

fn options(context: &Context) -> Value {
    let mut options = Map::new();
    let mut set = |key: &str, setting: &str| {
        if let Some(value) = context
            .settings
            .get(setting, context.language)
            .filter(|value| !value.is_null())
        {
            options.insert(key.to_owned(), value.clone());
        }
    };
    set("configPath", "oxc.configPath");
    set("tsConfigPath", "oxc.tsConfigPath");
    set("unusedDisableDirectives", "oxc.unusedDisableDirectives");
    set("typeAware", "oxc.typeAware");
    set("fixKind", "oxc.fixKind");
    set("rulesCustomization", "oxc.lint.customization");
    set("run", "oxc.lint.run");
    let disable_nested = context.bool("oxc.disableNestedConfig").unwrap_or(false);
    options.insert("disableNestedConfig".into(), disable_nested.into());
    let mut flags = Map::new();
    flags.insert(
        "disable_nested_config".into(),
        disable_nested.to_string().into(),
    );
    if let Some(fix_kind) = context.string("oxc.fixKind") {
        flags.insert("fix_kind".into(), fix_kind.into());
    }
    options.insert("flags".into(), flags.into());
    Value::Object(options)
}

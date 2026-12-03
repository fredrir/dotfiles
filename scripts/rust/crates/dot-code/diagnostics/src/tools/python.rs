use std::path::PathBuf;

use serde_json::{Value, json};

use super::{Context, Plan, Tool};

const PYLANCE_OFF_WARNINGS: [&str; 4] = [
    "reportMissingImports",
    "reportMissingModuleSource",
    "reportInvalidTypeForm",
    "reportUndefinedVariable",
];

pub const TOOL: Tool = Tool {
    name: "basedpyright",
    extension: "ms-python.vscode-pylance",
    languages: &["python"],
    plan,
};

fn plan(context: &Context) -> Result<Option<Plan>, String> {
    if context.extensions.get(TOOL.extension).is_none()
        || context
            .string("python.languageServer")
            .is_some_and(|server| server == "None")
    {
        return Ok(None);
    }
    let venv = venv(context);
    let installed = venv
        .iter()
        .map(|venv| venv.join("bin/basedpyright-langserver"))
        .find(|path| path.is_file())
        .or_else(|| context.which("basedpyright-langserver"));
    let (program, mut args) = match installed {
        Some(program) => (program, Vec::new()),
        None => match context.which("uvx") {
            Some(uvx) => (
                uvx,
                vec![
                    "--quiet".into(),
                    "--from".into(),
                    "basedpyright".into(),
                    "basedpyright-langserver".into(),
                ],
            ),
            None => (
                context
                    .which("pyright-langserver")
                    .ok_or("basedpyright not found")?,
                Vec::new(),
            ),
        },
    };
    args.push("--stdio".into());

    let interpreter = context
        .string("python.defaultInterpreterPath")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .or_else(|| venv.map(|venv| venv.join("bin/python")))
        .or_else(|| context.which("python3"));
    let mut analysis = context.section("python.analysis");
    if !analysis.is_object() {
        analysis = json!({});
    }
    if analysis["typeCheckingMode"].is_null() {
        analysis["typeCheckingMode"] = json!("off");
    }
    if analysis["typeCheckingMode"] == "off" {
        if !analysis["diagnosticSeverityOverrides"].is_object() {
            analysis["diagnosticSeverityOverrides"] = json!({});
        }
        let overrides = &mut analysis["diagnosticSeverityOverrides"];
        for rule in PYLANCE_OFF_WARNINGS {
            if overrides[rule].is_null() {
                overrides[rule] = json!("warning");
            }
        }
    }
    let python = json!({ "pythonPath": interpreter, "analysis": analysis });
    let pyright = json!({ "analysis": analysis });

    let mut launch = context.launch(TOOL.name, program);
    launch.args = args;
    launch.answer = Box::new(move |section| match section {
        Some("python") => python.clone(),
        Some("basedpyright" | "pyright") => pyright.clone(),
        Some("python.analysis" | "basedpyright.analysis") => pyright["analysis"].clone(),
        _ => Value::Null,
    });
    Ok(Some(Plan::Lsp(Box::new(launch))))
}

pub fn venv(context: &Context) -> Option<PathBuf> {
    context
        .path
        .ancestors()
        .skip(1)
        .take_while(|directory| directory.starts_with(context.root))
        .flat_map(|directory| [directory.join(".venv"), directory.join("venv")])
        .find(|venv| venv.join("bin/python").exists())
}

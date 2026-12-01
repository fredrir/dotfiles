use dot_code_workspace::snippet::{Diagnostic, Position, Range, Severity};
use globset::Glob;
use serde_json::Value;

use super::{Adjust, Context, Plan, Run, Tool};

pub const TOOL: Tool = Tool {
    name: "eslint",
    extension: "dbaeumer.vscode-eslint",
    languages: &[
        "javascript",
        "javascriptreact",
        "typescript",
        "typescriptreact",
    ],
    plan,
};

const CONFIGS: &[&str] = &[
    "eslint.config.js",
    "eslint.config.cjs",
    "eslint.config.mjs",
    "eslint.config.ts",
    "eslint.config.cts",
    "eslint.config.mts",
    ".eslintrc",
    ".eslintrc.js",
    ".eslintrc.cjs",
    ".eslintrc.json",
    ".eslintrc.yaml",
    ".eslintrc.yml",
];

fn plan(context: &Context) -> Result<Option<Plan>, String> {
    if context.extensions.get(TOOL.extension).is_none()
        || context.bool("eslint.enable") == Some(false)
    {
        return Ok(None);
    }
    if let Some(languages) = context.section("eslint.validate").as_array()
        && !languages
            .iter()
            .any(|language| language.as_str() == Some(context.language))
    {
        return Ok(None);
    }
    let (Some(cwd), Some(program)) = (context.nearest(CONFIGS), context.node_bin("eslint")) else {
        return Ok(None);
    };
    Ok(Some(Plan::Command(Run {
        name: TOOL.name,
        program,
        args: vec![
            "--format".into(),
            "json-with-metadata".into(),
            context.path.as_os_str().to_owned(),
        ],
        cwd,
        parse,
        adjust: Some(adjust(context)),
    })))
}

fn parse(output: &[u8]) -> Result<Vec<Diagnostic>, String> {
    let report: Value =
        serde_json::from_slice(output).map_err(|error| format!("unreadable output: {error}"))?;
    let (results, meta) = match &report {
        Value::Array(results) => (results.clone(), Value::Null),
        report => (
            report["results"].as_array().cloned().unwrap_or_default(),
            report["metadata"]["rulesMeta"].clone(),
        ),
    };
    Ok(results
        .iter()
        .flat_map(|result| result["messages"].as_array().cloned().unwrap_or_default())
        .filter_map(|message| {
            let text = message["message"].as_str()?;
            if message["ruleId"].is_null() && text.starts_with("File ignored") {
                return None;
            }
            let severity = match message["severity"].as_u64() {
                Some(2) => Severity::Error,
                Some(1) => Severity::Warning,
                _ => return None,
            };
            let position = |line: &str, column: &str| {
                Some(Position {
                    line: u32::try_from(message[line].as_u64()?.saturating_sub(1)).ok()?,
                    character: u32::try_from(message[column].as_u64()?.saturating_sub(1)).ok()?,
                })
            };
            let start = position("line", "column")?;
            let rule = message["ruleId"].as_str();
            Some(Diagnostic {
                severity,
                range: Range {
                    start,
                    end: position("endLine", "endColumn").unwrap_or(start),
                },
                message: text.to_owned(),
                source: Some("eslint".into()),
                code: rule.map(str::to_owned),
                href: rule.and_then(|rule| meta[rule]["docs"]["url"].as_str().map(str::to_owned)),
                hover: Vec::new(),
            })
        })
        .collect())
}

fn adjust(context: &Context) -> Adjust {
    let quiet = context.bool("eslint.quiet") == Some(true);
    let customizations: Vec<(bool, globset::GlobMatcher, String)> = context
        .section("eslint.rules.customizations")
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|customization| {
            let rule = customization["rule"].as_str()?;
            let (negated, pattern) = rule
                .strip_prefix('!')
                .map_or((false, rule), |pattern| (true, pattern));
            let matcher = Glob::new(pattern).ok()?.compile_matcher();
            Some((
                negated,
                matcher,
                customization["severity"].as_str()?.to_owned(),
            ))
        })
        .collect();
    Box::new(move |mut diagnostic| {
        let rule = diagnostic.code.clone().unwrap_or_default();
        let customization = customizations
            .iter()
            .rev()
            .find(|(negated, matcher, _)| matcher.is_match(&rule) != *negated)
            .map(|(_, _, severity)| severity.as_str());
        diagnostic.severity = match (customization, diagnostic.severity) {
            (Some("off" | "info"), _) | (Some("downgrade"), Severity::Warning) => return None,
            (Some("warn") | Some("downgrade"), _) => Severity::Warning,
            (Some("error" | "upgrade"), _) => Severity::Error,
            (_, severity) => severity,
        };
        (!quiet || diagnostic.severity == Severity::Error).then_some(diagnostic)
    })
}

#[cfg(test)]
#[path = "../../tests/unit/tools/eslint_tests.rs"]
mod tests;

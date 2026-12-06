use std::path::PathBuf;

use lsp_types::TextEdit;
use serde::{Deserialize, Serialize};

use crate::documents::Document;

#[derive(Debug, Deserialize)]
pub struct Params {
    pub path: PathBuf,
    pub language: String,
    pub text: String,
}

#[derive(Debug, Default, Serialize)]
pub struct Removed {
    pub edits: Vec<TextEdit>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub skipped: Option<&'static str>,
}

impl Removed {
    fn skipped(reason: &'static str) -> Self {
        Self {
            edits: Vec::new(),
            skipped: Some(reason),
        }
    }
}

pub fn remove_unused(params: Params) -> Removed {
    let edits = match params.language.as_str() {
        "javascript" | "javascriptreact" | "typescript" | "typescriptreact" => {
            dot_code_typescript::remove_unused_imports(&params.text, &params.path, &params.language)
        }
        "lua" => dot_code_lua::remove_unused_imports(&params.text),
        _ => return Removed::skipped("unsupported language"),
    };
    let Some(edits) = edits else {
        return Removed::skipped("syntax error");
    };
    let document = Document::new(params.text, String::new(), 0);
    Removed {
        edits: edits
            .into_iter()
            .map(|edit| TextEdit {
                range: document.lsp_range(&edit.range),
                new_text: edit.text,
            })
            .collect(),
        skipped: None,
    }
}

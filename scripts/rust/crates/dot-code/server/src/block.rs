use std::ops::Range;
use std::path::{Path, PathBuf};

use doc_purge_core::{engine, lang};
use dot_code_core::block;
use serde::{Deserialize, Serialize};

use crate::documents::Document;

#[derive(Debug, Deserialize)]
pub struct Params {
    pub path: PathBuf,
    pub language: String,
    pub text: String,
    pub selections: Vec<lsp_types::Range>,
}

#[derive(Debug, Default, Serialize)]
pub struct Selected {
    pub ranges: Vec<Option<lsp_types::Range>>,
}

pub fn select(params: Params) -> Selected {
    let document = Document::new(params.text, String::new(), 0);
    let source = document.text();
    let selections: Option<Vec<Range<usize>>> = params
        .selections
        .into_iter()
        .map(|selection| document.range(selection))
        .collect();
    let Some(selections) = selections else {
        return Selected::default();
    };
    let script = match params.language.as_str() {
        "javascript" | "javascriptreact" | "typescript" | "typescriptreact" => {
            dot_code_typescript::enclosing_blocks(
                source,
                &params.path,
                &params.language,
                &selections,
            )
        }
        _ => None,
    };
    let blocks = script.unwrap_or_else(|| {
        let regions = block::brackets(source, &opaque(source, &params.path, &params.language));
        selections
            .iter()
            .map(|selection| {
                block::enclosing(&regions, selection)
                    .into_iter()
                    .find(|region| region != selection)
            })
            .collect()
    });
    Selected {
        ranges: blocks
            .iter()
            .map(|block| block.as_ref().map(|range| document.lsp_range(range)))
            .collect(),
    }
}

fn opaque(source: &str, path: &Path, language: &str) -> Vec<Range<usize>> {
    if source.contains('\0') {
        return Vec::new();
    }
    let Some(language) = lang::for_path(path).or_else(|| lang::for_token(language)) else {
        return Vec::new();
    };
    let Ok(scanned) = engine::scan(source.as_bytes(), language.dialect.syntax()) else {
        return Vec::new();
    };
    scanned
        .comments
        .into_iter()
        .map(|comment| comment.span)
        .chain(scanned.texts.into_iter().map(|text| text.body))
        .collect()
}

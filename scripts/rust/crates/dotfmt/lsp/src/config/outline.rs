use lsp_types::{DocumentSymbol, FoldingRange, FoldingRangeKind, SymbolKind};

use crate::documents::Document;

use super::syntax::{Block, Entry, Kind, Span, Tree};

pub fn symbols(document: &Document, tree: &Tree) -> Vec<DocumentSymbol> {
    tree.blocks
        .iter()
        .map(|block| block_symbol(document, block))
        .collect()
}

fn block_symbol(document: &Document, block: &Block) -> DocumentSymbol {
    let selection = block.label();
    let children = block
        .entries
        .iter()
        .map(|entry| match entry {
            Entry::Block(nested) => block_symbol(document, nested),
            Entry::Setting(setting) => symbol(
                document,
                setting.key.clone(),
                setting.value.as_ref().map(|value| value.text.clone()),
                SymbolKind::PROPERTY,
                &setting.span,
                &setting.key_span,
                Vec::new(),
            ),
            Entry::Item(item) => symbol(
                document,
                item.text.clone(),
                None,
                SymbolKind::STRING,
                &item.span,
                &item.span,
                Vec::new(),
            ),
        })
        .collect();
    let (name, kind) = match block.kind {
        Kind::Global => ("global".to_owned(), SymbolKind::NAMESPACE),
        Kind::Files(files) => (files.name().to_owned(), SymbolKind::ARRAY),
        Kind::List => (block.name.clone(), SymbolKind::ARRAY),
        Kind::Language(_) => (block.name.clone(), SymbolKind::MODULE),
        Kind::Unknown if block.name.is_empty() => ("{}".to_owned(), SymbolKind::OBJECT),
        Kind::Unknown => (block.name.clone(), SymbolKind::OBJECT),
    };
    symbol(
        document,
        name,
        None,
        kind,
        &block.span,
        &selection,
        children,
    )
}

fn symbol(
    document: &Document,
    name: String,
    detail: Option<String>,
    kind: SymbolKind,
    span: &Span,
    selection: &Span,
    children: Vec<DocumentSymbol>,
) -> DocumentSymbol {
    #[allow(deprecated)]
    DocumentSymbol {
        name,
        detail,
        kind,
        tags: None,
        deprecated: None,
        range: document.lsp_range(span),
        selection_range: document.lsp_range(selection),
        children: (!children.is_empty()).then_some(children),
    }
}

pub fn folding(document: &Document, tree: &Tree) -> Vec<FoldingRange> {
    let mut ranges = Vec::new();
    for block in &tree.blocks {
        fold_block(document, block, &mut ranges);
    }
    let mut run: Option<(u32, u32)> = None;
    for comment in &tree.comments {
        let line = document.position(comment.span.start).line;
        let end = document.position(comment.span.end).line;
        let alone = document
            .line_text(line as usize)
            .trim_start()
            .starts_with('#');
        run = match run {
            Some((first, last)) if alone && line == last + 1 => Some((first, end)),
            previous => {
                ranges.extend(previous.and_then(comment_fold));
                (alone || end > line).then_some((line, end))
            }
        };
    }
    ranges.extend(run.and_then(comment_fold));
    ranges
}

fn fold_block(document: &Document, block: &Block, ranges: &mut Vec<FoldingRange>) {
    let text = document.text();
    let first = document.position(block.open).line;
    let last = match block.close {
        Some(close) => {
            let line = document.position(close).line;
            let leads = document
                .line_text(line as usize)
                .trim_start()
                .starts_with('}');
            if leads { line.saturating_sub(1) } else { line }
        }
        None => document.position(text.len()).line,
    };
    if last > first {
        ranges.push(FoldingRange {
            start_line: first,
            end_line: last,
            kind: Some(FoldingRangeKind::Region),
            ..FoldingRange::default()
        });
    }
    for nested in block.blocks() {
        fold_block(document, nested, ranges);
    }
}

fn comment_fold((first, last): (u32, u32)) -> Option<FoldingRange> {
    (last > first).then(|| FoldingRange {
        start_line: first,
        end_line: last,
        kind: Some(FoldingRangeKind::Comment),
        ..FoldingRange::default()
    })
}

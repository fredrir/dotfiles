use crate::{Block, COMMENT_CLOSE, COMMENT_OPEN, Span};

pub fn append(source: &str, block: &Block, entry: &str) -> String {
    let Some(close) = block.close else {
        return source.to_owned();
    };
    let start = line_start(source, close);
    let outer = indentation(source, start);
    let inner = block
        .nodes
        .iter()
        .rev()
        .map(|node| (line_start(source, node.span.start), node.span.start))
        .find(|(start, node)| source[*start..*node].trim().is_empty())
        .map_or_else(
            || format!("{outer}  "),
            |(start, _)| indentation(source, start).to_owned(),
        );
    if source[start..close].trim().is_empty() {
        return format!("{}{inner}{entry}\n{}", &source[..start], &source[start..]);
    }
    format!(
        "{}\n{inner}{entry}\n{outer}{}",
        source[..close].trim_end(),
        &source[close..]
    )
}

pub fn removal(source: &str, span: &Span) -> Span {
    let start = line_start(source, span.start);
    let end = source[span.end..]
        .find('\n')
        .map_or(source.len(), |length| span.end + length + 1);
    let tail = source[span.end..end].trim();
    let commented = tail.starts_with('#')
        && (!tail.starts_with(COMMENT_OPEN) || tail.find(COMMENT_CLOSE) == Some(tail.len() - 2));
    if source[start..span.start].trim().is_empty() && (tail.is_empty() || commented) {
        start..end
    } else {
        span.clone()
    }
}

fn line_start(source: &str, offset: usize) -> usize {
    source[..offset].rfind('\n').map_or(0, |index| index + 1)
}

fn indentation(source: &str, start: usize) -> &str {
    let line = &source[start..];
    &line[..line.len() - line.trim_start_matches([' ', '\t']).len()]
}

use crate::{Kind, Node, QUOTES, parse};

pub fn value(text: &str) -> String {
    written(text, |candidate| {
        only(&format!("{{\nkey = {candidate}\n}}"), |node| {
            node.value().is_some_and(|value| value.text == text)
        })
    })
}

pub fn key(text: &str) -> String {
    written(text, |candidate| {
        only(&format!("{{\n{candidate} = value\n}}"), |node| {
            node.name.text == text && node.value().is_some_and(|value| value.text == "value")
        })
    })
}

pub fn item(text: &str) -> String {
    written(text, |candidate| {
        only(&format!("{{\n{candidate}\n}}"), |node| {
            node.kind == Kind::Item && node.name.text == text
        })
    })
}

fn written(text: &str, reads_back: impl Fn(&str) -> bool) -> String {
    if !text.is_empty() && reads_back(text) {
        return text.to_owned();
    }
    let quote = QUOTES
        .into_iter()
        .find(|quote| !text.contains(*quote))
        .unwrap_or(QUOTES[0]);
    let mut quoted = String::with_capacity(text.len() + 2);
    quoted.push(quote);
    for ch in text.chars() {
        if ch == quote || ch == '\\' {
            quoted.push('\\');
        }
        quoted.push(ch);
    }
    quoted.push(quote);
    quoted
}

fn only(source: &str, accepts: impl Fn(&Node) -> bool) -> bool {
    let document = parse(source);
    if !document.errors.is_empty() || !document.comments.is_empty() {
        return false;
    }
    let [root] = document.nodes.as_slice() else {
        return false;
    };
    matches!(root.block().map(|block| block.nodes.as_slice()), Some([node]) if accepts(node))
}

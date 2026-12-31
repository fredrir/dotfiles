#![forbid(unsafe_code)]

use std::borrow::Cow;
use std::io::{self, BufWriter, IsTerminal, Write};

use rustc_hash::FxHashMap;
use unicode_width::UnicodeWidthStr;
use workstation::{ColorMode, Style};

use crate::tree::{Measure, Row, RowKind};

const SPACES: [u8; 256] = [b' '; 256];

pub(crate) fn stdout_is_styled() -> bool {
    ColorMode::Auto.enabled(io::stdout().is_terminal())
}

pub(crate) fn plain_value(measure: Measure, lines: bool) -> String {
    if lines {
        grouped(measure.lines)
    } else {
        human_size(measure.bytes)
    }
}

pub(crate) fn human_size(bytes: u64) -> String {
    let mut buf = [0u8; 32];
    format_human_size(bytes, &mut buf).to_owned()
}

pub(crate) fn format_human_size(bytes: u64, buf: &mut [u8; 32]) -> &str {
    const UNITS: [&str; 6] = ["kB", "MB", "GB", "TB", "PB", "EB"];
    const SCALES: [u64; 6] = [
        1_000,
        1_000_000,
        1_000_000_000,
        1_000_000_000_000,
        1_000_000_000_000_000,
        1_000_000_000_000_000_000,
    ];

    if bytes < 1_000 {
        let len = write_u64(bytes, buf);
        buf[len..len + 2].copy_from_slice(b" B");
        return std::str::from_utf8(&buf[..len + 2]).unwrap_or("");
    }

    let mut idx = 0usize;
    while idx + 1 < SCALES.len() && bytes >= SCALES[idx + 1] {
        idx += 1;
    }

    let mut scale = SCALES[idx];
    if idx + 1 < SCALES.len() && bytes >= scale * 999 + scale / 2 {
        idx += 1;
        scale = SCALES[idx];
    }

    let unit = UNITS[idx].as_bytes();
    let ten_threshold = scale * 9 + (scale / 20) * 19;
    let mut len = if bytes < ten_threshold {
        let tenths = (bytes + scale / 20) / (scale / 10);
        let whole = tenths / 10;
        let frac = tenths % 10;
        let mut n = write_u64(whole, buf);
        buf[n] = b'.';
        n += 1;
        buf[n] = b'0' + (frac as u8);
        n + 1
    } else {
        let whole = (bytes / scale) + u64::from(bytes % scale >= scale / 2);
        write_u64(whole, buf)
    };

    buf[len] = b' ';
    len += 1;
    buf[len..len + unit.len()].copy_from_slice(unit);
    len += unit.len();
    std::str::from_utf8(&buf[..len]).unwrap_or("")
}

pub(crate) fn grouped(value: u64) -> String {
    let mut buf = [0u8; 32];
    format_grouped(value, &mut buf).to_owned()
}

pub(crate) fn format_grouped(mut value: u64, buf: &mut [u8; 32]) -> &str {
    let mut pos = buf.len();
    let mut digits = 0usize;
    loop {
        if digits > 0 && digits.is_multiple_of(3) {
            pos -= 1;
            buf[pos] = b',';
        }
        pos -= 1;
        buf[pos] = b'0' + ((value % 10) as u8);
        value /= 10;
        digits += 1;
        if value == 0 {
            break;
        }
    }
    std::str::from_utf8(&buf[pos..]).unwrap_or("")
}

fn format_plain_value(measure: Measure, lines: bool, buf: &mut [u8; 32]) -> &str {
    if lines {
        format_grouped(measure.lines, buf)
    } else {
        format_human_size(measure.bytes, buf)
    }
}

fn write_u64(mut value: u64, dst: &mut [u8]) -> usize {
    let mut tmp = [0u8; 20];
    let mut pos = tmp.len();
    loop {
        pos -= 1;
        tmp[pos] = b'0' + ((value % 10) as u8);
        value /= 10;
        if value == 0 {
            break;
        }
    }
    let len = tmp.len() - pos;
    dst[..len].copy_from_slice(&tmp[pos..]);
    len
}

pub(crate) struct Palette {
    directory: Option<String>,
    link: Option<String>,
    executable: Option<String>,
    file: Option<String>,
    extensions: FxHashMap<String, String>,
    has_multi_dot: bool,
}

impl Palette {
    fn gnu_defaults() -> Palette {
        Palette {
            directory: Some("01;34".to_string()),
            link: Some("01;36".to_string()),
            executable: Some("01;32".to_string()),
            file: None,
            extensions: FxHashMap::default(),
            has_multi_dot: false,
        }
    }

    pub(crate) fn from_env() -> Palette {
        let ls = std::env::var("LS_COLORS").ok();
        let eza = std::env::var("EZA_COLORS").ok();
        Palette::from_tables(ls.as_deref(), eza.as_deref())
    }

    pub(crate) fn from_tables(ls_colors: Option<&str>, eza_colors: Option<&str>) -> Palette {
        let mut palette = Palette::gnu_defaults();
        if let Some(table) = ls_colors
            && !table.is_empty()
        {
            palette.apply(table);
        }
        if let Some(table) = eza_colors
            && !table.is_empty()
        {
            palette.apply(table);
        }
        palette
    }

    #[cfg(test)]
    pub(crate) fn parse(table: &str) -> Palette {
        let mut palette = Palette::gnu_defaults();
        palette.apply(table);
        palette
    }

    fn reset(&mut self) {
        self.directory = None;
        self.link = None;
        self.executable = None;
        self.file = None;
        self.extensions.clear();
        self.has_multi_dot = false;
    }

    fn apply(&mut self, table: &str) {
        let mut current_key: Option<&str> = None;
        let mut current_value = String::new();

        let flush = |palette: &mut Palette, key: Option<&str>, value: &mut String| {
            let Some(key) = key else {
                value.clear();
                return;
            };
            palette.insert(key, value.as_str());
            value.clear();
        };

        for segment in table.split(':') {
            if segment == "reset" {
                flush(self, current_key.take(), &mut current_value);
                self.reset();
                continue;
            }
            if let Some((key, value)) = segment.split_once('=') {
                flush(self, current_key.take(), &mut current_value);
                current_key = Some(key);
                current_value.push_str(value);
            } else if current_key.is_some()
                && segment.bytes().all(|b| b.is_ascii_digit() || b == b';')
            {
                current_value.push(':');
                current_value.push_str(segment);
            } else {
                flush(self, current_key.take(), &mut current_value);
            }
        }
        flush(self, current_key.take(), &mut current_value);
    }

    fn insert(&mut self, key: &str, color: &str) {
        let value = (!color.is_empty()).then(|| color.to_string());
        match key {
            "di" => self.directory = value,
            "ln" => {
                if color != "target" {
                    self.link = value;
                }
            }
            "ex" => self.executable = value,
            "fi" => self.file = value,
            _ => {
                if let Some(extension) = key.strip_prefix("*.")
                    && !extension.is_empty()
                {
                    let lower = extension.to_ascii_lowercase();
                    match value {
                        Some(code) => {
                            if lower.contains('.') {
                                self.has_multi_dot = true;
                            }
                            self.extensions.insert(lower, code);
                        }
                        None => {
                            self.extensions.remove(&lower);
                        }
                    }
                }
            }
        }
    }

    pub(crate) fn color(&self, row: &Row, base_lower: &str) -> Option<&str> {
        match row.kind {
            RowKind::Directory => self.directory.as_deref(),
            RowKind::Link => self.link.as_deref(),
            _ if row.executable => self.executable.as_deref(),
            _ => self.extension_color(base_lower).or(self.file.as_deref()),
        }
    }

    fn extension_color(&self, base_lower: &str) -> Option<&str> {
        if self.extensions.is_empty() {
            return None;
        }
        if self.has_multi_dot {
            for (index, _) in base_lower.match_indices('.') {
                if index > 0
                    && let Some(color) = self.extensions.get(&base_lower[index + 1..])
                {
                    return Some(color.as_str());
                }
            }
            return None;
        }
        extension_of(base_lower)
            .and_then(|extension| self.extensions.get(extension))
            .map(String::as_str)
    }
}

#[cfg(test)]
pub(crate) fn basename(name: &str) -> String {
    name.rsplit('/').next().unwrap_or(name).to_lowercase()
}

fn basename_lower<'a>(name: &'a str, scratch: &'a mut String) -> &'a str {
    let base = name.rsplit('/').next().unwrap_or(name);
    if base
        .bytes()
        .all(|b| b.is_ascii() && !b.is_ascii_uppercase())
    {
        return base;
    }
    scratch.clear();
    if base.is_ascii() {
        scratch.push_str(base);
        scratch.make_ascii_lowercase();
    } else {
        for ch in base.chars() {
            for lower in ch.to_lowercase() {
                scratch.push(lower);
            }
        }
    }
    scratch.as_str()
}

pub(crate) fn extension_of(base: &str) -> Option<&str> {
    match base.rsplit_once('.') {
        Some((stem, extension)) if !stem.is_empty() => Some(extension),
        _ => None,
    }
}

pub(crate) fn icon_for(row: &Row, base_lower: &str) -> char {
    if row.kind == RowKind::Directory {
        return '\u{f115}';
    }
    match base_lower {
        "dockerfile" => return '\u{e650}',
        "makefile" | "justfile" => return '\u{e673}',
        "license" | "license.md" | "license.txt" => return '\u{f02d}',
        "readme" | "readme.md" => return '\u{f00ba}',
        _ => {}
    }
    if base_lower.starts_with(".git") {
        return '\u{f02a2}';
    }
    match extension_of(base_lower).unwrap_or("") {
        "rs" => '\u{e68b}',
        "py" => '\u{e606}',
        "js" | "mjs" | "cjs" => '\u{e74e}',
        "ts" => '\u{e628}',
        "tsx" | "jsx" => '\u{e7ba}',
        "json" => '\u{e60b}',
        "toml" => '\u{e6b2}',
        "yaml" | "yml" => '\u{e8eb}',
        "md" => '\u{f48a}',
        "sh" | "zsh" | "bash" => '\u{f489}',
        "lua" => '\u{e620}',
        "go" => '\u{e65e}',
        "c" | "h" => '\u{e61e}',
        "cpp" | "cc" | "hpp" => '\u{e61d}',
        "html" => '\u{f13b}',
        "css" => '\u{e749}',
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "ico" => '\u{f1c5}',
        "svg" => '\u{f0559}',
        "pdf" => '\u{f1c1}',
        "zip" | "gz" | "tar" | "xz" | "zst" | "bz2" | "7z" => '\u{f410}',
        "lock" => '\u{f023}',
        "conf" | "cfg" | "ini" => '\u{f107b}',
        "nix" => '\u{f313}',
        "txt" => '\u{f15c}',
        _ => '\u{f086f}',
    }
}

pub(crate) fn sanitize_display(name: &str) -> Cow<'_, str> {
    if name.bytes().all(|b| (0x20..0x7f).contains(&b)) {
        return Cow::Borrowed(name);
    }
    if !name.chars().any(char::is_control) {
        return Cow::Borrowed(name);
    }
    let mut escaped = String::with_capacity(name.len() + 8);
    for ch in name.chars() {
        if ch.is_control() {
            match ch {
                '\n' => escaped.push_str("\\n"),
                '\r' => escaped.push_str("\\r"),
                '\t' => escaped.push_str("\\t"),
                _ => {
                    for part in ch.escape_default() {
                        escaped.push(part);
                    }
                }
            }
        } else {
            escaped.push(ch);
        }
    }
    Cow::Owned(escaped)
}

#[inline]
pub(crate) fn display_width(text: &str) -> usize {
    if text.is_ascii() {
        text.len()
    } else {
        UnicodeWidthStr::width(text)
    }
}

fn write_spaces(out: &mut impl Write, mut count: usize) -> io::Result<()> {
    while count > 0 {
        let chunk = count.min(SPACES.len());
        out.write_all(&SPACES[..chunk])?;
        count -= chunk;
    }
    Ok(())
}

pub(crate) fn write_table(
    out: &mut impl Write,
    rows: &[Row],
    total: Measure,
    lines: bool,
    styled: bool,
    palette: Option<&Palette>,
) -> io::Result<()> {
    let style = Style::for_stdout_with_color(styled);
    let prefix = if styled { 2 } else { 0 };
    let value_header = if lines { "LINES" } else { "SIZE" };

    let mut total_buf = [0u8; 32];
    let total_text = format_plain_value(total, lines, &mut total_buf);

    let mut name_width = "NAME".len().max("Total".len());
    let mut value_width = value_header.len().max(total_text.len());
    let mut val_buf = [0u8; 32];
    let mut row_widths = Vec::with_capacity(rows.len());

    for row in rows {
        let display = sanitize_display(&row.name);
        let width = display_width(&display);
        row_widths.push(width);
        name_width = name_width.max(width + prefix);
        let val = format_plain_value(row.measure, lines, &mut val_buf);
        value_width = value_width.max(val.len());
    }

    let mut lower_scratch = String::with_capacity(64);
    for (row, &width) in rows.iter().zip(&row_widths) {
        let display = sanitize_display(&row.name);
        let pad = name_width - width - prefix;
        let value = format_plain_value(row.measure, lines, &mut val_buf);
        let val_pad = value_width - value.len();

        match palette {
            Some(palette) => {
                let base = if row.kind == RowKind::Directory {
                    ""
                } else {
                    basename_lower(&display, &mut lower_scratch)
                };
                let icon = icon_for(row, base);
                match palette.color(row, base) {
                    Some(color) => {
                        if styled && valid_sgr(color) {
                            write!(out, "\x1b[{color}m{icon} {display}\x1b[0m")?;
                        } else {
                            write!(out, "{icon} {display}")?;
                        }
                    }
                    None => write!(out, "{icon} {display}")?,
                }
            }
            None => out.write_all(display.as_bytes())?,
        }
        write_spaces(out, pad + 2 + val_pad)?;
        out.write_all(value.as_bytes())?;
        out.write_all(b"\n")?;
    }

    let rule_width = name_width + value_width + 2;
    writeln!(out, "{}", style.dim(&"─".repeat(rule_width)))?;

    let total_line = format!("{:<name_width$}  {:>value_width$}", "Total", total_text);
    writeln!(out, "{}", style.bold(&total_line))?;
    out.flush()
}

fn valid_sgr(code: &str) -> bool {
    !code.is_empty()
        && code
            .bytes()
            .all(|byte| byte.is_ascii_digit() || byte == b';' || byte == b':')
}

pub(crate) fn print_table(
    rows: &[Row],
    total: Measure,
    lines: bool,
    styled: bool,
) -> io::Result<()> {
    let palette = styled.then(Palette::from_env);
    let stdout = io::stdout();
    let mut out = BufWriter::with_capacity(128 * 1024, stdout.lock());
    write_table(&mut out, rows, total, lines, styled, palette.as_ref())
}

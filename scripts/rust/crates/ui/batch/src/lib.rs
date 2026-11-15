#![forbid(unsafe_code)]

use ui_terminal::text;
use ui_theme::Style;

pub const ROWS: usize = 12;
pub const WIDTH: usize = 100;

pub fn width() -> usize {
    ui_terminal::terminal_width()
        .filter(|columns| *columns >= 40)
        .unwrap_or(WIDTH)
}

pub struct Row {
    label: String,
    detail: String,
}

impl Row {
    pub fn new(label: impl Into<String>) -> Self {
        Self {
            label: label.into(),
            detail: String::new(),
        }
    }

    pub fn detailed(label: impl Into<String>, detail: impl Into<String>) -> Self {
        Self {
            label: label.into(),
            detail: detail.into(),
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Decision {
    Proceed,
    Stop,
    Interrupted,
}

pub struct Options {
    pub every_row: bool,
    pub dry: bool,
    pub yes: bool,
}

pub struct Run<'a> {
    program: &'a str,
    targets: &'a [String],
    style: &'a Style,
    options: Options,
}

impl<'a> Run<'a> {
    pub fn new(
        program: &'a str,
        targets: &'a [String],
        style: &'a Style,
        options: Options,
    ) -> Self {
        Self {
            program,
            targets,
            style,
            options,
        }
    }

    pub fn heading(&self) {
        println!();
        println!(
            "  {}  {}",
            self.style.bold(self.program),
            self.style.teal(&self.targets.join(" "))
        );
    }

    pub fn section(&self, header: &str, rows: &[Row]) {
        if rows.is_empty() {
            return;
        }
        println!();
        println!("  {}", self.style.bold(header));
        self.list(rows);
    }

    pub fn list(&self, rows: &[Row]) {
        if rows.is_empty() {
            return;
        }
        let limit = if self.options.every_row {
            usize::MAX
        } else {
            ROWS
        };
        let shown = rows.len().min(limit);
        let detail = rows[..shown]
            .iter()
            .map(|row| text::width(&row.detail))
            .max()
            .unwrap_or(0);
        let gap = if detail > 0 { 2 } else { 0 };
        let room = width().saturating_sub(4 + gap + detail).max(16);
        let labels: Vec<String> = rows[..shown]
            .iter()
            .map(|row| text::truncate_front(&row.label, room))
            .collect();
        let left = labels
            .iter()
            .map(|label| text::width(label))
            .max()
            .unwrap_or(0);
        for (row, label) in rows[..shown].iter().zip(&labels) {
            if row.detail.is_empty() {
                println!("    {label}");
            } else {
                let pad = " ".repeat(left.saturating_sub(text::width(label)));
                println!("    {label}{pad}  {}", row.detail);
            }
        }
        if rows.len() > shown {
            let more = format!("\u{2026} and {} more", rows.len() - shown);
            println!("    {}", self.style.dim(&more));
        }
    }

    pub fn summary(&self, text: &str) {
        println!();
        println!("  {text}");
    }

    pub fn note(&self, header: &str, text: &str) {
        println!();
        println!("  {}", self.style.bold(header));
        println!("    {}", self.style.dim(text));
    }

    pub fn decide(&self) -> Decision {
        if self.options.dry {
            return Decision::Stop;
        }
        if self.options.yes {
            return Decision::Proceed;
        }
        println!();
        match ui_cli::confirm("  Continue? [Y/n] ") {
            Some(true) => Decision::Proceed,
            Some(false) => {
                println!("{}: cancelled", self.program);
                Decision::Stop
            }
            None => {
                println!();
                Decision::Interrupted
            }
        }
    }

    pub fn apply<T>(&self, items: &[T], mut act: impl FnMut(&T) -> Result<(), String>) -> usize {
        let mut failures = 0;
        for item in items {
            if let Err(error) = act(item) {
                eprintln!("{}: {error}", self.program);
                failures += 1;
            }
        }
        println!();
        println!("  {}", self.style.dim("done"));
        failures
    }
}

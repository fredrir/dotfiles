use std::io::{self, Stdout, Write};

use crossterm::execute;
use crossterm::terminal::{EnterAlternateScreen, LeaveAlternateScreen};
use ratatui::Terminal;

use crate::raw::RawMode;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Step {
    ShowCursor,
    LeaveAlternateScreen,
    DisableRawMode,
}

fn steps(alternate: bool, raw: bool) -> Vec<Step> {
    let mut steps = vec![Step::ShowCursor];
    if alternate {
        steps.push(Step::LeaveAlternateScreen);
    }
    if raw {
        steps.push(Step::DisableRawMode);
    }
    steps
}

pub struct Alternate {
    terminal: Terminal<crate::Backend<Stdout>>,
    raw: RawMode,
    alternate: bool,
}

impl Alternate {
    pub fn new() -> io::Result<Self> {
        let raw = RawMode::enable()?;
        let mut stdout = io::stdout();
        if let Err(error) = execute!(stdout, EnterAlternateScreen) {
            leave(&mut stdout);
            return Err(error);
        }
        let mut terminal = match Terminal::new(crate::Backend::new(crate::SgrWriter::new(stdout))) {
            Ok(terminal) => terminal,
            Err(error) => {
                leave(&mut io::stdout());
                return Err(error);
            }
        };
        if let Err(error) = terminal.hide_cursor() {
            let _ = terminal.show_cursor();
            leave(terminal.backend_mut());
            return Err(error);
        }
        Ok(Self {
            terminal,
            raw,
            alternate: true,
        })
    }

    pub fn terminal(&mut self) -> &mut Terminal<crate::Backend<Stdout>> {
        &mut self.terminal
    }
}

fn leave(writer: &mut impl Write) {
    let _ = execute!(writer, LeaveAlternateScreen);
}

impl Drop for Alternate {
    fn drop(&mut self) {
        for step in steps(self.alternate, self.raw.is_enabled()) {
            match step {
                Step::ShowCursor => {
                    let _ = self.terminal.show_cursor();
                }
                Step::LeaveAlternateScreen => {
                    let _ = execute!(self.terminal.backend_mut(), LeaveAlternateScreen);
                    self.alternate = false;
                }
                Step::DisableRawMode => {
                    let _ = self.raw.disable();
                }
            }
        }
    }
}

#[cfg(test)]
#[path = "../tests/unit/alternate_tests.rs"]
mod tests;

local dot_term = require "plugins.dot_term"

return dot_term.action {
  QuickTerminal = { args = { "zsh", "-lc", "exec \"$HOME/.cargo/bin/glyph-search\"" } },
}
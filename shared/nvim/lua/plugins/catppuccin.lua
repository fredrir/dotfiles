local gh = require "gh"
local theme = require "theme"

vim.pack.add { gh "catppuccin/nvim" }

require("catppuccin").setup(theme.options)

vim.cmd.colorscheme(theme.colorscheme)
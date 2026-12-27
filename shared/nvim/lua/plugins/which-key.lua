local gh = require "gh"

-- Shows pending keybinds
vim.pack.add { gh "folke/which-key.nvim" }
require("which-key").setup {
  delay = 0,
  icons = { mappings = vim.g.have_nerd_font },
  spec = {
    { "<leader>s", group = "[S]earch", mode = { "n", "v" } },
    { "<leader>t", group = "[T]oggle" },
  },
}
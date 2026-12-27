local gh = require "gh"

vim.pack.add {
  gh "nvim-neo-tree/neo-tree.nvim",
  gh "nvim-lua/plenary.nvim",
  gh "MunifTanjim/nui.nvim",
}

-- nvim-tree/nvim-web-devicons
-- auto_clean_after_session_restore = true,

require("neo-tree").setup {
  filtered_items = { visible = true, hide_dotfiles = false },

  filesystem = {
    window = {
      mappings = {
        ["'"] = function()
          vim.cmd "wincmd p"
        end,
      },
    },
  },
}
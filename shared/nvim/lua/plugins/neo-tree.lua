local gh = require "gh"

vim.pack.add {
  gh "nvim-neo-tree/neo-tree.nvim",
  gh "nvim-lua/plenary.nvim",
  gh "MunifTanjim/nui.nvim",
}

-- nvim-tree/nvim-web-devicons

require("neo-tree").setup {
  auto_clean_after_session_restore = true,

  filesystem = {
    filtered_items = { visible = true, hide_dotfiles = false },

    window = {
      mappings = {
        ["'"] = function()
          vim.cmd "wincmd p"
        end,
      },
    },
  },
}


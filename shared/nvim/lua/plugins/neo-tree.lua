vim.pack.add {
  { src = "https://github.com/nvim-neo-tree/neo-tree.nvim", version = vim.version.range "*" },
  "https://github.com/nvim-lua/plenary.nvim",
  "https://github.com/MunifTanjim/nui.nvim",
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
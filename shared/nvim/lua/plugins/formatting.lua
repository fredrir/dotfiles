local gh = require "gh"

vim.pack.add { gh "stevearc/conform.nvim" }
require("conform").setup {
  notify_on_error = false,
  format_on_save = function(bufnr)
    local enabled_filetypes = {
      json = true,
      typescript = true,
      lua = true,
      python = true,
    }
    if enabled_filetypes[vim.bo[bufnr].filetype] then
      return { timeout_ms = 500 }
    else
      return nil
    end
  end,
  default_format_opts = {
    lsp_format = "fallback",
  },
  -- External formatters in here.
  formatters_by_ft = {
    rust = { "rustfmt" },
    -- Conform can also run multiple formatters sequentially
    -- python = { "isort", "black" },
    --
    javascript = { "prettierd", "prettier", stop_after_first = true },
  },
}
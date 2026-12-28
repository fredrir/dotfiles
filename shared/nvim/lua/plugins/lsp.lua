local servers = require "servers"
local gh = require "gh"

vim.pack.add {
  gh "neovim/nvim-lspconfig",
  gh "mason-org/mason.nvim",
  gh "mason-org/mason-lspconfig.nvim",
  gh "WhoIsSethDaniel/mason-tool-installer.nvim",
}

require("mason").setup {}

require("mason-lspconfig").setup {
  automatic_enable = true,
}

local ensure_installed = vim.tbl_keys(servers or {})
vim.list_extend(ensure_installed, {})

require("mason-tool-installer").setup { ensure_installed = ensure_installed }

for name, server in pairs(servers) do
  vim.lsp.config(name, server)
  vim.lsp.enable(name)
end


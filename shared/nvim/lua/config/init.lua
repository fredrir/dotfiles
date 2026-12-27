vim.loader.enable()
vim.g.mapleader = " "
vim.g.maplocalleader = " "
vim.g.have_nerd_font = false

require "config.options"

require "config.keymap"
require "config.commands"
require "config.package"

require "config.health"
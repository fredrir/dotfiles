local wezterm = require "wezterm"
local adopt_pane = require "utils.mux.adopt_pane"

local plugin_root = wezterm.home_dir .. "/dot/term"
local package_path = plugin_root .. "/plugin/init.lua"

package.path = plugin_root .. "/plugin/?.lua;" .. plugin_root .. "/plugin/?/init.lua;" .. package.path
local dot_term = dofile(package_path) --[[@as TabsPlugin]]

local M = { plugin = dot_term, action = dot_term.action }

function M.apply_to_config(config)
  dot_term.apply_to_config(config, { settings = {}, hooks = { adoptable = adopt_pane.peer_domain } })
end

return M
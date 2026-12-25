local wezterm = require "wezterm" ---@type Wezterm

---@class SshMuxHost
---@field home string
---@field wezterm string
---@field dotfiles? boolean has this repository: its mux is the `localmux` service, and attach mirrors `~/…`

---@type table<string, SshMuxHost>
local hosts = {
  darkie = { home = "/home/darkie", wezterm = "/home/darkie/.local/bin/wezterm", dotfiles = true },
  ntnu = { home = "/home/ubuntu", wezterm = "/home/ubuntu/.local/bin/wezterm" },
}

---@type boolean
local supported = false
for _, kind in ipairs(wezterm.mux.local_pane_layout_domains or {}) do
  if kind == "unix" then
    supported = true
    break
  end
end

return {
  hosts = hosts,
  supported = supported,
}
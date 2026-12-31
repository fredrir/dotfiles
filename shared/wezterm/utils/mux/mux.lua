local wezterm = require "wezterm"

local mux = {}

---@param home string
---@return string socket of the `localmux` this config serves under that home
function mux.socket_in(home)
  return home .. "/.local/share/dot-term/localmux.sock"
end

mux.localmux_socket = mux.socket_in(wezterm.home_dir)

mux.detach_pane = wezterm.action_callback(function(_window, pane)
  pane:move_to_new_window "__detached"
end)

return mux
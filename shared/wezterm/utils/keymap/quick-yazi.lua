local wezterm = require "wezterm" ---@type Wezterm
local dot_term = require "plugins.dot_term"

local quick_yazi = dot_term.action {
  QuickTerminal = { args = { "zsh", "-lc", "yazi" }, set_environment_variables = { YAZI_CD = "1" } },
}

wezterm.on("user-var-changed", function(window, pane, name, value)
  if name ~= "YAZI_CD" or value == "" then
    return
  end

  window:perform_action(quick_yazi, pane)

  local tab = window:active_tab()
  local shell = tab and tab:active_pane()
  if shell and shell:get_user_vars().WEZTERM_PROG == "" then
    window:perform_action(wezterm.action.SendString("\x1b[5;30020~" .. value .. "\a"), shell)
  end
end)

return quick_yazi

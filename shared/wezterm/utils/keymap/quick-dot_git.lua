local wezterm = require "wezterm" ---@type Wezterm
local dot_term = require "plugins.dot_term"

---@param command string
---@return Action
local function action(command)
  local quick_dot_git = dot_term.action {
    QuickTerminal = { args = { "zsh", "-lc", command }, width = 0.94, height = 0.94 },
  }

  return wezterm.action_callback(function(window, pane)
    if pane:get_user_vars().WEZTERM_GIT == "0" then
      return
    end
    window:perform_action(quick_dot_git, pane)
  end)
end

return {
  open = action "\"$HOME/.cargo/bin/dot-git\"",
  log = action "\"$HOME/.cargo/bin/dot-git\" log",
}
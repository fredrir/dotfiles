local wezterm = require "wezterm" ---@type Wezterm
local platform = require "utils.platform"
local remote = require "utils.remote"

---@param window Window
---@param pane Pane
---@param path string
local function open_remote(window, pane, path)
  local target = remote.ssh_target(window, pane)
  if not target then
    wezterm.log_error "VS Code: SSH target not found"
    return
  end

  local authority = "ssh-remote+" .. target

  if path:sub(-1) ~= "/" then
    path = path .. "/"
  end

  local command = ("code --remote %s %s"):format(wezterm.shell_quote_arg(authority), wezterm.shell_quote_arg(path))

  wezterm.background_child_process {
    "/bin/zsh",
    "-lic",
    command,
  }
end

---@param window Window
---@param pane Pane
---@param path string
local function open(window, pane, path)
  if platform.is_remote(pane) then
    open_remote(window, pane, path)
  elseif platform.is_mac then
    wezterm.background_child_process {
      "/usr/bin/open",
      "-a",
      "Visual Studio Code",
      path,
    }
  elseif platform.is_linux then
    local command = "cd " .. wezterm.shell_quote_arg(path) .. " && code ."

    wezterm.background_child_process {
      "/bin/zsh",
      "-lic",
      command,
    }
  end
end

local open_cwd = wezterm.action_callback(function(window, pane)
  local cwd = pane:get_current_working_dir()

  if not cwd or cwd.scheme ~= "file" or not cwd.file_path then
    return
  end

  open(window, pane, cwd.file_path)
end)

return {
  cwd = open_cwd,
  open = open,
}
local wezterm = require "wezterm" ---@type Wezterm
local dotfile = require "utils.dotfile"
local hwire_session = require "utils.hwire-session"
local str = require "utils.str"
local runtime = require "utils.runtime"
local is_remote = require("utils.remote").is_remote
local host = require "domain.hosts"
local ssh_hosts = require "domain.ssh-hosts"
local ssh_mux = require "domain.ssh-mux"

local MUX_ROUTE = dotfile.compiled_dir .. "/mux-route"
local SOCKET = require("utils.mux.mux").localmux_socket
local CLI = wezterm.executable_dir .. "/dot-term"
local MUX_TIMEOUT_SECONDS = 15
local ISOLATED = [[
cd -- "$1" 2>/dev/null
shift
exec /usr/bin/env -i WEZTERM_PANE="$WEZTERM_PANE" WEZTERM_UNIX_SOCKET="$WEZTERM_UNIX_SOCKET" "$@"
]]
---@type table<integer, true>
local pending = {}

---@type string[] homes an attach mirrors `~/…` between
local mirrored_homes = { host.origin.home }
if host.target then
  table.insert(mirrored_homes, host.target.home)
end
for _, remote in pairs(ssh_mux.hosts) do
  if remote.dotfiles then
    table.insert(mirrored_homes, remote.home)
  end
end

---@param ... string|number
---@return string?, string?
local function mux(...)
  local args = {
    "/usr/bin/perl",
    "-e",
    "alarm shift; exec @ARGV or die $!",
    tostring(MUX_TIMEOUT_SECONDS),
    "/usr/bin/env",
    "WEZTERM_UNIX_SOCKET=" .. SOCKET,
    CLI,
    "cli",
    "--prefer-mux",
    "--no-auto-start",
  }
  for _, arg in ipairs { ... } do
    table.insert(args, tostring(arg))
  end
  local ok, stdout, stderr = wezterm.run_child_process(args)
  if ok then
    return stdout
  end
  local message = str.trim(stderr)
  return nil,
    message ~= "" and message or ("localmux: unreachable; in %ds; run \ndot-term-restart"):format(MUX_TIMEOUT_SECONDS)
end

---@class AttachTarget
---@field domain string
---@field home string? home for the isolated login zsh; the domain's default shell when nil
---@field session string?
---@field mirror_cwd boolean? start in the directory matching the source pane's

---@return AttachTarget?, string?
---@param target string a host, or `peer`
local function resolve(target)
  if target == host.origin.hostname then
    return { domain = "local", home = host.origin.home, mirror_cwd = true }
  end

  local peer = host.target
  if peer and (target == "peer" or target == peer.hostname) then
    local ok, stdout, stderr = wezterm.run_child_process { MUX_ROUTE, peer.hostname }
    if not ok then
      return nil, "mux-route: " .. str.trim(stderr)
    end
    local domain = str.trim(stdout)
    local session = hwire_session.for_domain(domain)
    if not session then
      return nil, "mux-route: invalid domain"
    end
    return { domain = domain, home = peer.home, session = session, mirror_cwd = true }
  end

  local remote = ssh_mux.hosts[target]
  if remote then
    if not ssh_mux.supported then
      return nil, target .. " needs a DotTerm build with unix local_pane_layout"
    end
    return { domain = target, home = remote.home, mirror_cwd = remote.dotfiles }
  end

  for _, name in ipairs(ssh_hosts()) do
    if name == target then
      return { domain = target }
    end
  end

  return nil, "unknown host: " .. target
end

---@class AttachLocation
---@field home string?
---@field cwd string

---@param pane Pane
---@param to AttachTarget
---@param location AttachLocation?
---@return string?
local function mirrored_cwd(pane, to, location)
  if not location then
    local cwd = pane:get_current_working_dir()
    if not cwd or cwd.scheme ~= "file" then
      return nil
    end
    location = { cwd = cwd.file_path }
    for _, home in ipairs(mirrored_homes) do
      if location.cwd == home or location.cwd:sub(1, #home + 1) == home .. "/" then
        location.home = home
        break
      end
    end
  end
  local cwd, home = location.cwd, location.home
  if cwd:sub(1, 1) ~= "/" then
    return nil
  end
  if home and to.home and (cwd == home or cwd:sub(1, #home + 1) == home .. "/") then
    return to.home .. cwd:sub(#home + 1)
  end
  return cwd
end

---@param to AttachTarget
---@param wait_for_ready boolean
---@param cwd string?
---@param go_to string?
---@return string[]
local function spawn_args(to, wait_for_ready, cwd, go_to)
  if not to.home then
    return { "--domain-name", to.domain }
  end
  return {
    "--domain-name",
    to.domain,
    "--cwd",
    to.home,
    "--",
    "/bin/sh",
    "-c",
    ISOLATED,
    "attach_mux",
    cwd or to.home,
    "HOME=" .. to.home,
    "TERM=xterm-256color",
    "COLORTERM=truecolor",
    "PATH=/usr/local/bin:/usr/bin:/bin",
    "HWIRE_SESSION=" .. (to.session or ""),
    "WEZTERM_PANE_READY=" .. (wait_for_ready and "1" or ""),
    "WEZTERM_GO_TO=" .. (go_to or ""),
    "zsh",
    "-l",
  }
end

---@return integer?, string?
---@param pane Pane
local function localmux_pane(pane)
  local metadata = pane:get_metadata() or {}
  local source = metadata.remote_pane_id
  if pane:get_domain_name() ~= "localmux" or type(source) ~= "number" then
    return nil, "requires localmux and the updated DotTerm build"
  end
  return source
end

---@param _ Window
---@param pane Pane
---@param source integer
---@param target string
---@param done fun(err: string?)
---@param location AttachLocation?
---@param go_to string?
local function replace(_, pane, source, target, done, location, go_to)
  if target == "toggle" then
    target = is_remote(pane) and host.origin.hostname or "peer"
  end
  local to, err = resolve(target)
  if not to then
    return done(err)
  end

  ---@type (string|number)[]
  local args = { "replace-pane", "--pane-id", source }
  if to.home then
    table.insert(args, "--wait-for-ready")
  end
  ---@type string?
  local cwd
  if to.mirror_cwd then
    cwd = mirrored_cwd(pane, to, location)
  end
  for _, arg in ipairs(spawn_args(to, to.home ~= nil, cwd, go_to)) do
    table.insert(args, arg)
  end
  local stdout, replace_error = mux(table.unpack(args))
  if not stdout then
    return done(replace_error)
  end
  local replacement = tonumber(stdout:match "^%s*(%d+)%s*$")
  if not replacement or replacement == source then
    return done "invalid replacement pane"
  end
  done()
end

---@param window Window
---@param pane Pane
---@param source integer
---@param target string
---@param done fun(err: string?)
local function new_tab(window, pane, source, target, done)
  local to, err = resolve(target)
  if not to then
    return done(err)
  end

  local tab = window:active_tab()
  local visible = tab and tab:active_pane()
  local placement = visible and visible:pane_id() ~= pane:pane_id() and localmux_pane(visible) or source
  local cwd = mirrored_cwd(pane, to)
  local stdout, spawn_error = mux("spawn", "--pane-id", placement, table.unpack(spawn_args(to, false, cwd)))
  if not stdout then
    return done(spawn_error)
  end
  local created = tonumber(stdout:match "^%s*(%d+)%s*$")
  if not created then
    return done "invalid new pane"
  end
  local _, activate_error = mux("activate-pane", "--pane-id", created)
  done(activate_error)
end

---@param pane Pane
---@param id string?
---@param message string?
local function reply(pane, id, message)
  if id then
    pcall(pane.send_text, pane, ("%s %s\a"):format(id, ((message or ""):gsub("%c", " "))))
  end
end

---@alias AttachAction fun(window: Window, pane: Pane, source: integer, target: string, done: fun(err: string?), location: AttachLocation?, go_to: string?)
---@alias AttachRequest fun(window: Window, pane: Pane, target: string, id?: string, location?: AttachLocation, go_to?: string)

---@param action AttachAction
---@return AttachRequest
local function once_per_pane(action)
  return function(window, pane, target, id, location, go_to)
    local pane_id = pane:pane_id()
    if pending[pane_id] then
      return reply(pane, id, "attach_mux: request already pending")
    end
    pending[pane_id] = true
    ---@param err string?
    local function done(err)
      pending[pane_id] = nil
      local message = err and "attach_mux: " .. err
      if message then
        wezterm.log_error(message)
      end
      reply(pane, id, message)
    end
    local source, source_error = localmux_pane(pane)
    if not source then
      return done(source_error)
    end
    local ok, err = pcall(action, window, pane, source, target, done, location, go_to)
    if not ok then
      done(tostring(err))
    end
  end
end

---@type table<string, AttachRequest>
local requests = {
  ATTACH_MUX = once_per_pane(replace),
}

wezterm.on("user-var-changed", function(window, pane, name, value)
  local request = requests[name]
  if not request then
    return
  end
  ---@type string?, string?
  local target, id = value:match "^v1:([%w._-]+):(%d+:%d+%.%d+)$"
  ---@type AttachLocation?
  local location
  if not target then
    ---@type string?, string?
    local home, cwd
    target, id, home, cwd = value:match "^v2:([%w._-]+):(%d+:%d+%.%d+)%z([^%z]+)%z([^%z]+)$"
    if target and cwd then
      location = { home = home, cwd = cwd }
    end
  end
  if target then
    request(window, pane, target, id, location)
  end
end)

local open_peer_tab = once_per_pane(new_tab)

return {
  toggle_host = wezterm.action_callback(function(window, pane)
    if runtime.pane_has_running_process(pane) then
      return
    end
    requests.ATTACH_MUX(window, pane, "toggle")
  end),
  ---@param name string an `attach_mux` host
  ---@return Action toggles the invoking split: elsewhere → that host; that host → GUI computer
  toggle = function(name)
    return wezterm.action_callback(function(window, pane)
      if runtime.pane_has_running_process(pane) then
        return
      end
      local there = pane:get_user_vars().WEZTERM_HOST == name
      requests.ATTACH_MUX(window, pane, there and host.origin.hostname or name)
    end)
  end,
  new_peer_tab = wezterm.action_callback(function(window, pane)
    open_peer_tab(window, pane, "peer")
  end),
  ---@param window Window
  ---@param pane Pane
  ---@param go_to string resolved by the peer's shell
  go_to_peer = function(window, pane, go_to)
    requests.ATTACH_MUX(window, pane, "peer", nil, nil, go_to)
  end,
  ---@return string? domain localmux reaches the peer through
  peer_domain = function()
    if not host.target then
      return nil
    end
    local to, err = resolve "peer"
    if not to then
      wezterm.log_error("peer_domain: " .. err)
    end
    return to and to.domain
  end,
}
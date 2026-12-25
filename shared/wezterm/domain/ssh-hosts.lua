local wezterm = require "wezterm" ---@type Wezterm
local host = require "domain.hosts"
local ssh_mux = require "domain.ssh-mux"

local SSH_DIR = wezterm.home_dir .. "/.ssh"

---@type table<string, true>
local mux_hosts = { [host.origin.hostname] = true }
if host.target then
  mux_hosts[host.target.hostname] = true
end

---@param pattern string
---@return string[]
local function include_paths(pattern)
  pattern = pattern:gsub("^~", wezterm.home_dir)
  if pattern:sub(1, 1) ~= "/" then
    pattern = SSH_DIR .. "/" .. pattern
  end
  return wezterm.glob(pattern)
end

---@param path string
---@param hosts table<string, true>
local function collect(path, hosts)
  for line in io.lines(path) do
    ---@type string?, string?
    local key, value = line:match "^%s*(%a+)[%s=]+(.-)%s*$"
    key = key and key:lower()
    if key == "include" and value then
      for pattern in value:gmatch "%S+" do
        for _, included in ipairs(include_paths(pattern)) do
          collect(included, hosts)
        end
      end
    elseif key == "host" and value then
      for name in value:gmatch "%S+" do
        if not name:find "[*?!]" then
          hosts[name] = true
        end
      end
    end
  end
end

local names ---@type string[]?

-- Not wezterm.enumerate_ssh_hosts: it resolves every host, which logs a warning per `Match exec` on every CLI call
---@return string[]
return function()
  if names then
    return names
  end

  ---@type table<string, true>
  local hosts = {}
  local config = SSH_DIR .. "/config"
  -- No config is no hosts, as on a machine that only receives connections
  if #wezterm.glob(config) > 0 then
    local ok, err = pcall(collect, config, hosts)
    if not ok then
      wezterm.log_warn("ssh hosts: " .. tostring(err))
    end
  end

  names = {}
  for name in pairs(hosts) do
    if not mux_hosts[name] and not ssh_mux.hosts[name] then
      table.insert(names, name)
    end
  end
  table.sort(names)
  return names
end
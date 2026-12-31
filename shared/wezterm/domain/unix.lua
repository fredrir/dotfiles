local wezterm = require "wezterm" ---@type Wezterm
local ssh_mux = require "domain.ssh-mux"
local mux = require "utils.mux.mux"

---@diagnostic disable: missing-fields
---@type UnixDomain[]
local domains = {
  {
    name = "localmux",
    socket_path = mux.localmux_socket,
    no_serve_automatically = true,
  },
}

---@param name string
---@param remote SshMuxHost
---@return string[]
local function proxy_command(name, remote)
  if not remote.dotfiles then
    return { "ssh", "-T", name, remote.dot_term, "cli", "--prefer-mux", "proxy" }
  end
  -- `cli` connects before it reads the config: name the socket that config serves, and leave starting it to the service
  local socket = "WEZTERM_UNIX_SOCKET=" .. mux.socket_in(remote.home)
  return { "ssh", "-T", name, "env", socket, remote.dot_term, "cli", "--prefer-mux", "--no-auto-start", "proxy" }
end

-- An SSH mux host only receives: it gets no domains of its own to dial
if ssh_mux.supported and not ssh_mux.hosts[wezterm.hostname()] then
  for name, remote in pairs(ssh_mux.hosts) do
    table.insert(domains, {
      name = name,
      proxy_command = proxy_command(name, remote),
      no_serve_automatically = true,
      local_pane_layout = true,
    })
  end
end

---@type Config
local unix_config = {
  unix_domains = domains,
  default_domain = "localmux",
  default_gui_startup_args = { "connect", "localmux" },
}
---@diagnostic enable: missing-fields

return unix_config
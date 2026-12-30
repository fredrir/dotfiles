local dot_term = require "plugins.dot_term"

return function(config)
  dot_term.apply_to_config(config)
end

-- -@type Config
-- local plugin_config = {}
-- return plugin_config
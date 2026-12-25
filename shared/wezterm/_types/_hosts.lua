---@class Pem
---@field key string
---@field cert string
---@field ca string

---@class IpAddress
---@field name InterfaceName
---@field address? string
---@field bind string
---@field dial? string

---@class Host
---@field hostname Hostname
---@field target? Hostname
---@field home string
---@field pem Pem
---@field ip IpAddress[]

---@class Hosts
---@field origin Host
---@field target? Host
---@field port integer
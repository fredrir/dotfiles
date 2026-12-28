-- Option / Alt =    <M-...>
-- Cmd          =    <C-...>
local map = vim.keymap.set

map("n", "'", "<cmd>Neotree focus<CR>", { desc = "Focus NeoTree" })

map("n", "<Esc>", "<cmd>nohlsearch<CR>")

map("n", "<M-r>", "<cmd>restart<CR>")

map("v", "J", ":m '>+1<CR>gv=gv", { desc = "Move selection down" })
map("v", "K", ":m '<-2<CR>gv=gv", { desc = "Move selection up" })

map("n", "<leader>e", "<cmd>Neotree toggle<CR>", { desc = "File [E]xplorer" })

-- Exit terminal
map("t", "<Esc><Esc>", "<C-\\><C-n>", { desc = "Exit terminal mode" })

-----** Neotree **-----
map("n", "\\", "<Cmd>Neotree reveal<CR>", { desc = "NeoTree reveal", silent = true })

-----** Utility **-----
vim.api.nvim_create_user_command("W", "w", {})
vim.api.nvim_create_user_command("Q", "q", {})
vim.api.nvim_create_user_command("WQ", "wq", {})
vim.api.nvim_create_user_command("Wq", "wq", {})

-----** Formatting **-----
map({ "n", "v" }, "<leader>f", function()
  require("conform").format { async = true }
end, { desc = "[F]ormat buffer" })
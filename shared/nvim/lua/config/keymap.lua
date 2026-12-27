local map = vim.keymap.set

map("n", "'", "<cmd>Neotree focus<CR>", { desc = "Focus NeoTree" })

map("n", "<Esc>", "<cmd>nohlsearch<CR>")

map("v", "J", ":m '>+1<CR>gv=gv", { desc = "Move selection down" })
map("v", "K", ":m '<-2<CR>gv=gv", { desc = "Move selection up" })

map("n", "<leader>e", "<cmd>Neotree toggle<CR>", { desc = "File [E]xplorer" })

-- Exit terminal
map("t", "<Esc><Esc>", "<C-\\><C-n>", { desc = "Exit terminal mode" })

-----** Neotree **-----
map("n", "\\", "<Cmd>Neotree reveal<CR>", { desc = "NeoTree reveal", silent = true })

-----** Formatting **-----
map({ "n", "v" }, "<leader>f", function()
  require("conform").format { async = true }
end, { desc = "[F]ormat buffer" })
-- Pure client state. Opening this overlay never sends a match command.
local help=false
UI.on("help",function()
    help=not help
    UI.set("help","text",help and "收起" or "说明")
    for _,id in ipairs({"instructions","hint0","hint1","hint2"}) do
        UI.set(id,"hidden",not help)
    end
end)

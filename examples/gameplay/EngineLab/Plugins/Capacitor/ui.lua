-- This local instruction panel never sends gameplay commands.
local open=false
UI.on("guide",function()
    open=not open
    for _,id in ipairs({"help","step1","step2","step3"}) do UI.set(id,"hidden",not open) end
end)

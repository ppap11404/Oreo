-- Help lives entirely on the local client.
local visible=false
UI.on("manual",function()
    visible=not visible
    UI.set("manual","text",visible and "收起" or "说明")
    for _,id in ipairs({"guide","row0","row1","row2","row3"}) do
        UI.set(id,"hidden",not visible)
    end
end)

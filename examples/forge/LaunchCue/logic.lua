-- The original weapon owns targeting, randomness and damage. React once
-- to each matching launch, without trying to guess subsequent impacts.
local cfg = Plugin.data("cue")
function on_start()
    local weapon = vera.try_lookup("SuperWeapon", cfg.weapon)
    if not weapon then
        Plugin.trace("unknown_weapon")
        return
    end
    Events.on("OnSuperWeapon", function(e)
        if e.id ~= weapon or not e.cell then return end
        local x, y = vera.cell_xy(e.cell)
        if not x then return end
        Plugin.trace("launch_"..x.."_"..y, e.id)
        Timeline.play(cfg.timeline, {cell=e.cell, owner=e.house})
    end)
end

Events.on("OnTimelineKey", function(e)
    if e.timeline == cfg.timeline then Plugin.trace("cue_"..e.at, e.status) end
end)

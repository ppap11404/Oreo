-- The demo uses the Studio sample. Actors, tags and ability data remain
-- ordinary mod content. The test plan is never loaded by the live game.
local player,emitter,opponent
local targets={}
local positions={{53,51},{55,49},{55,47}}
local function place(slot)
    local xy=positions[slot]
    local id=assert(Entity.spawn("Target",opponent,vera.cell(xy[1],xy[2])))
    targets[slot]=id
end

function on_start()
    player=assert(vera.humans()[1])
    local camp=vera.find{type="NAHAND",viewpoint=player,where={{"Relation","==",2}}}
    opponent=vera.get(assert(camp[1],"Choose sample/breakwater.map"),"Owner")
    assert(vera.set(opponent,"ControlDomains",3)==0)
    emitter=assert(vera.find{owner=player,type="APOC"}[1],"Choose sample/breakwater.map")
    Mode.hero(player,emitter)
    assert(Entity.apply(emitter,"Emitter"))
    Resources.open(player)
    for i=1,3 do place(i) end
    View.set("hits",0)
    View.set("casts",0)
    View.set("battery",100)
    Timer.every(90,function()
        for i=1,3 do
            if not Entity.alive(targets[i]) then place(i) end
        end
    end)
end

Events.on("OnTimelineKey",function(e)
    assert(e.status==0,"cue failed "..e.timeline.."."..e.kind.." status "..e.status)
end)
Events.on("OnAbilityCast",function(e)
    if e.subject~=emitter then return end
    local row=Entity.get(emitter,"Capacitor")
    Entity.set(emitter,"Capacitor",{casts=row.casts+1})
    View.set("casts",row.casts+1)
end)
Events.on("OnAbilityPulse",function(e)
    if e.name~="Arc" then return end
    Entity.set(e.subject,"Capacitor",{contacts=#e.targets})
    View.set("hits",#e.targets)
    for _,id in ipairs(e.targets) do
        local row=Entity.get(id,"Dummy")
        if row then Entity.set(id,"Dummy",{hits=row.hits+1}) end
    end
end)
Events.on("OnAttributeChanged",function(e)
    if e.name=="charge" and e.subject==emitter then View.set("battery",e.value) end
end)
Events.on("OnTagChanged",function(e)
    if e.name=="Ionized" then View.set("shock",e.count>0 and 1 or nil,e.subject) end
end)

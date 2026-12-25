-- Exercise the SDK alongside rules.lua and (optionally) a map script.
-- Never issue a human order or spend the legacy probe's random draws.
local cycles,keys,finished=0,0,0
local order={}
AI.register("exercise",function(b)
    cycles=cycles+1
    assert(Resources.pay(b.owner,{power=1}))
    Attributes.add(b.actor,"stance",-1)
    Attributes.modify(b.actor,"stance","lab","percent",500,6)
    State.set("cycles",cycles)
    return true
end)
Events.on("OnTimelineKey",function(e)
    assert(e.name=="phase" and e.status==0)
    order[e.id]=(order[e.id] or 0)*10+e.value
    keys=keys+1
    View.set("keys",keys)
end)
Events.on("OnTimelineFinished",function(e)
    assert(order[e.id]==1234)
    order[e.id]=nil
    finished=finished+1
    if finished==2 then Plugin.log("SDK_NETWORK_TIMELINES_OK") end
end)
function on_start()
    local humans=vera.humans()
    assert(#humans==2)
    for _,house in ipairs(humans) do
        Resources.open(house)
        local row=vera.find{owner=house,where={{"Health",">",0}}}
        assert(AI.start(assert(row[1]),"cycle"))
    end
    Timer.every(48,function()
        assert(cycles>0 and State.get("cycles")==cycles and keys>=8 and finished>=2)
        View.set("runs",finished)
    end)
end

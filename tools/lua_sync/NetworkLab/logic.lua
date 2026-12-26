-- Exercise the SDK alongside rules.lua and (optionally) a map script.
-- Never issue a human order or spend the legacy probe's random draws.
local cycles,keys,finished=0,0,0
local order,actors={},{}
Events.on("OnAbilityPulse",function(e)
    local counter=assert(Entity.get(e.subject,"LabCounter"))
    assert(Entity.set(e.subject,"LabCounter",{shots=counter.shots+1}))
end)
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
        local ref=assert(row[1])
        actors[house]=ref
        assert(Entity.apply(ref,"Pilot"))
        assert(AI.startMany({ref},"cycle")==1)
        assert(Ability.cast(ref,"Warmup"))
        local ok,why=Ability.cast(ref,"Warmup")
        assert(not ok and why=="busy" and Attributes.get(ref,"charge")==30)
        Timer.after(4,function()
            local ready,reason=Ability.canCast(ref,"Warmup")
            assert(not ready and reason=="cooldown" and Attributes.get(ref,"charge")==30)
        end)
    end
    Timer.after(6,function()
        for _,house in ipairs(humans) do
            local ref=actors[house]
            assert(Tags.has(ref,"Charging") and Ability.state(ref,"Warmup").charges==1)
            assert(Entity.get(ref,"LabCounter").shots==1)
        end
    end)
    Timer.after(23,function()
        local refs=Entity.query({"LabCounter","#Harness"})
        local shots=Entity.column(refs,"LabCounter","shots")
        assert(#refs==2 and shots[1]==1 and shots[2]==1 and AI.stats().total>0)
        for _,ref in ipairs(refs) do
            assert(not Tags.has(ref,"Charging") and Ability.state(ref,"Warmup").charges==2)
            assert(Attributes.get(ref,"charge")==30)
        end
        Plugin.log("SDK_ENGINE_KIT_OK")
    end)
    Timer.every(48,function()
        assert(cycles>0 and State.get("cycles")==cycles and keys>=8 and finished>=2)
        View.set("runs",finished)
    end)
end

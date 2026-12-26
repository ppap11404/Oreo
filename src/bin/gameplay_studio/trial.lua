-- Compiled only into the temporary simulation script of a Studio trial.
-- Published scalar observations go to the desktop recorder, not to logs.
local start,tick=on_start,on_frame
local actors,owners,counters,initial,first={},{},{},{},nil
local function event(e)
    local k=e.name
    return function(record)
        local id=record.subject
        if not id then return end
        local key=k.."."..(record.name or "")
        local counts=counters[id] or {}
        counters[id]=counts
        counts[key]=(counts[key] or 0)+1
    end
end
for _,kind in ipairs({"OnAbilityCast","OnAbilityRejected","OnAbilityPulse","OnAbilityEnd","OnEffectApplied","OnEffectRemoved"}) do
    Events.on(kind,event({name=kind}))
end
local function cell(coords)
    if coords then return vera.cell(coords[1],coords[2]) end
end
local function actor(id,def,us)
    local h=us
    if def.owner=="enemy" then
        local list=vera.find{viewpoint=us,where={{"Relation","==",2},{"Health",">",0}},limit=1}
        assert(list[1],"trial needs an enemy")
        h=assert(vera.get(list[1],"Owner"))
    end
    local idref
    if def.type then
        assert(vera.try_lookup("TechnoType",def.type),"unknown type "..def.type.." for actor "..id)
    end
    if def.at then
        local at=cell(def.at)
        if def.archetype then idref=Entity.spawn(def.archetype,h,at)
        else
            local t=assert(vera.try_lookup("TechnoType",def.type))
            idref=vera.action("CreateObject",at,{house=h,id=t,arg=5})
        end
        assert(idref and idref>0 and vera.get(idref,"Cell")==at,"cannot place "..id)
    else
        local list=vera.find{owner=h,type=def.type,where={{"Health",">",0}},limit=def.index or 1}
        idref=list[def.index or 1]
        assert(idref,"actor not found: "..id)
        if def.archetype then
            assert(Entity.archetype(idref)==def.archetype or Entity.apply(idref,def.archetype),"cannot apply "..def.archetype)
        end
    end
    actors[id],owners[id]=idref,h
    initial[id]=vera.get(idref,"Health")
end
function on_start(n)
    if start then start(n) end
    local us=assert(vera.humans()[1])
    for id,def in pairs(case.actors) do actor(id,def,us) end
end
local function action(a)
    local id=actors[a.actor]
    local target=actors[a.target] or cell(a.cell)
    local op=a.op
    if op=="cast" then return Ability.cast(id,a.name,target)
    elseif op=="grant" then return Ability.grant(id,a.name)
    elseif op=="cancel" then return Ability.cancel(id,a.name)
    elseif op=="revoke" then return Ability.revoke(id,a.name)
    elseif op=="effect" then return Effect.apply(a.name,id,target or id)~=nil
    elseif op=="dispel" then return Effect.dispel(id,a.name)>0
    elseif op=="tag" then return Tags.add(id,a.name,"trial",a.duration)
    elseif op=="untag" then return Tags.remove(id,a.name,"trial")
    elseif op=="attribute" then Attributes.set(id,a.name,a.value) return true
    elseif op=="component" then return Entity.set(id,a.name,{[a.field]=a.value})
    elseif op=="ai" then return AI.start(id,a.name)
    elseif op=="stopAI" then return AI.stop(id)
    end
    local _,rc
    if op=="damage" then
        local warhead=assert(vera.try_lookup("Warhead",a.name))
        _,rc=vera.action("Damage",target,{other=id,id=warhead,value=a.value})
    elseif op=="heal" then _,rc=vera.action("Heal",id,{value=a.value})
    elseif op=="move" then _,rc=vera.action("SetMission",id,{arg=2,cell=target})
    elseif op=="attack" then _,rc=vera.action("SetMission",id,{arg=1,other=target})
    elseif op=="teleport" then _,rc=vera.action("Teleport",id,{cell=target})
    end
    return rc==0
end
local function observe(q)
    local id,key,metric=actors[q.actor],q.name,q.metric
    if metric=="ai" then return AI.stats()[key] end
    if metric=="entities" then return Entity.stats()[key] end
    if metric=="timers" then return Timer.stats()[key] end
    if metric=="event" then return (counters[id] or {})[key] or 0 end
    if metric=="money" then return vera.get(owners[q.actor],"Money") end
    if metric=="resource" then return Resources.get(owners[q.actor],key) end
    local live=Entity.alive(id)
    if metric=="alive" then return live and 1 or 0 end
    if metric=="health" then return live and vera.get(id,"Health") or 0 end
    if metric=="lostHealth" then return initial[q.actor]-(live and vera.get(id,"Health") or 0) end
    if not live then return nil end
    if metric=="attribute" then return Attributes.get(id,key) end
    if metric=="attributeBase" then return Attributes.base(id,key) end
    if metric=="component" then return (Entity.get(id,key) or {})[q.field] end
    if metric=="effect" then return Effect.count(id,key) end
    if metric=="tag" then return Tags.count(id,key) end
    if metric=="x" or metric=="y" then
        local x,y=vera.cell_xy(vera.get(id,"Cell"))
        if metric=="x" then return x end
        return y
    end
    local s=Ability.state(id,key)
    if metric=="granted" then return s and 1 or 0 end
    if not s then return nil end
    if metric=="casting" then return s.casting and 1 or 0 end
    if metric=="cooldown" then return s.remaining end
    return s[metric]
end
local agenda={}
for index,a in ipairs(case.actions or {}) do
    agenda[a.frame]=agenda[a.frame] or {}
    local entries=agenda[a.frame]
    entries[#entries+1]=function()
        local ok,why=action(a)
        if not ok and a.op=="cast" and type(why)=="string" then
            why=why:match("^[^.]+")
            for code,reason in ipairs(reasons) do
                if why==reason then View.set("trial.r"..index,code) break end
            end
        end
        View.set("trial.a"..index,ok and 1 or 0)
    end
end
for index,q in ipairs(case.assertions) do
    agenda[q.frame]=agenda[q.frame] or {}
    local entries=agenda[q.frame]
    entries[#entries+1]=function()
        local value=observe(q)
        if value~=nil then View.set("trial.q"..index,value) end
        View.set("trial.t"..index,q.frame)
    end
end
function on_frame(n)
    if tick then tick(n) end
    first=first or n
    local index=n-first+1
    if index>case.frames then return end
    if agenda[index] then for _,run in ipairs(agenda[index]) do run() end end
    View.set("trial.tick",n)
    View.set("trial.frame",index)
end

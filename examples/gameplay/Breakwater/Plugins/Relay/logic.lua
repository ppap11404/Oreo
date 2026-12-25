-- Breakwater • protect the uplink, pilot the heavy tank, spend energy wisely.
local plating=Plugin.require("pilot.plating")
local relay,opponent,defenders,leader,warhead
local config=Plugin.data("defense")
local game=Plugin.data("mode")
local active,wave,hits,orders={},0,0,0

local function alive(actor)
    return actor and (vera.get(actor,"Health") or 0)>0
end

local function equip(house,actor)
    local shield=plating.equip{actor=actor,house=house}
    View.set("shield",shield,house)
    Attributes.get(actor,"power")
    Plugin.trace("pilot",actor)
end

Events.on("OnRespawn",function(e) equip(e.house,e.subject) end)

Commands.register("salvo",{actor=true,target="cell",range=17,cooldown=90},function(e)
    if not Resources.pay(e.sender,{energy=35}) then return false end
    Timeline.play("salvo",{
        actor=e.actor,cell=e.cell,owner=e.sender,
        damage=Attributes.get(e.actor,"power")
    })
end)

Commands.register("charge",{cooldown=154},function(e)
    local actor=Mode.actor(e.sender)
    if not alive(actor) or not Resources.pay(e.sender,{energy=24}) then return false end
    plating.charge(actor)
    Attributes.modify(actor,"power","surge","percent",5000,135)
    Timeline.play("surge",{actor=actor,owner=e.sender})
end)

local function needsRepair()
    return alive(relay) and vera.get(relay,"Health")<vera.get(relay,"Strength")
end

Commands.register("repair",{cooldown=120},function(e)
    if not needsRepair() or not Resources.pay(e.sender,{energy=18}) then return false end
    vera.action("Heal",relay,{value=140})
    vera.light(vera.get(relay,"Cell"),"small")
end)

Events.on("OnTimelineKey",function(e)
    if e.status~=0 then Plugin.trace("miss."..e.kind,e.status) end
    if e.name~="impact" then return end
    local owner=e.context.owner
    local targets=vera.find{viewpoint=owner,cell=e.cell,radius=e.value*256,limit=64,
        where={{"Relation","==",2},{"Health",">",0}}}
    for _,actor in ipairs(targets) do
        if alive(actor) then
            vera.action("Damage",actor,{id=warhead,value=e.context.damage})
        end
    end
    hits=hits+#targets
    View.set("hits",hits)
    Plugin.trace("impact",#targets)
end)

Events.on("OnBehaviorStep",function(e)
    if e.status=="success" then
        orders=orders+1
        View.set("orders",orders)
    end
end)

local function update()
    if not alive(relay) then Mode.finish(nil) return false end
    local enemies=0
    for id in pairs(active) do
        if alive(id) then
            enemies=enemies+1
        else
            active[id]=nil
            AI.stop(id)
            Mode.award(leader,1)
            if game.victory=="score" and Mode.teamScore(Mode.team(leader))>=game.scoreLimit then return false end
        end
    end
    View.set("threat",enemies)
    View.set("station",vera.get(relay,"Health"))
    for _,h in ipairs(defenders) do
        local actor=Mode.actor(h)
        local pilot=alive(actor)
        View.set("shield",pilot and plating.read(actor) or 0,h)
        View.set("pilotHP",pilot and vera.get(actor,"Health") or 0,h)
        View.set("power",pilot and Attributes.get(actor,"power") or 0,h)
        View.set("canFire",pilot and Resources.get(h,"energy")>=35 and 1 or 0,h)
        View.set("canCharge",pilot and Resources.get(h,"energy")>=24 and 1 or 0,h)
        View.set("canRepair",needsRepair() and Resources.get(h,"energy")>=18 and 1 or 0,h)
    end
end

local function raid()
    if not alive(relay) then return false end
    wave=wave+1
    local goal=vera.get(relay,"Cell")
    local n=0
    for id in pairs(active) do if alive(id) then n=n+1 end end
    local amount=2+wave//2
    if amount>6 then amount=6 end
    for i=1,amount do
        if n>=16 then break end
        local at=config.lanes[1+(i+wave-2)%#config.lanes]
        local kind=config.units[1+(i+wave-2)%#config.units]
        local actor=Mode.spawn(opponent,kind,vera.cell(at[1]+(i-1)//3,at[2]))
        if actor and actor>0 then
            active[actor]=true
            AI.start(actor,"assault",{goal=goal})
            n=n+1
        else Plugin.trace("blocked",i) end
    end
    View.set("wave",wave)
    Plugin.trace("raid",wave)
end

function on_start()
    defenders=vera.humans()
    leader=assert(defenders[1],"Breakwater needs a player")
    -- The map carries neutral structures. Assign them by role at startup,
    -- independently of the local player's name or faction.
    local function claim(kind,x,y)
        local options=vera.find{type=kind,cell=vera.cell(x,y),radius=4*256}
        local obj=assert(options[1],"Use the Breakwater demo map")
        assert(vera.set(obj,"Owner",leader)==0,"cannot transfer "..kind)
        return obj
    end
    relay=claim("GAPOWR",46,49)
    claim("GAPILL",47,44)
    local bases=vera.find{type="NAHAND",viewpoint=leader,where={{"Relation","==",2}}}
    opponent=vera.get(assert(bases[1],"enemy camp absent"),"Owner")
    -- Keep the computer commander from reassigning scripted raiders.
    -- Production (1) and Forces (2) are under this mod's control.
    assert(vera.set(opponent,"ControlDomains",1|2)==0,"enemy control unavailable")
    warhead=vera.lookup("Warhead","AP")
    View.set("maxStation",vera.get(relay,"Strength"))
    View.set("goal",game.scoreLimit or 0)
    for i,h in ipairs(defenders) do
        local pilots=vera.find{owner=h,type="APOC"}
        local actor=pilots[1] or Mode.spawn(h,"APOC",vera.cell(47+i,46))
        assert(actor and actor>0,"no pilot available")
        Mode.hero(h,actor)
        equip(h,actor)
        View.set("maxPilotHP",vera.get(actor,"Strength"),h)
    end
    update()
    Timer.every(6,update)
    Timer.after(config.firstWave,function()
        raid()
        Timer.every(config.waveInterval,raid)
    end)
end

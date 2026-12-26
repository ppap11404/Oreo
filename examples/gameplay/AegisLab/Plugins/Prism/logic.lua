-- Only this plugin knows about the Aegis tank. Native simulation supplies
-- normal weapon fire, flight, armour and the atomic return-to-sender decision.
local cfg=Plugin.data("reactor")
local skills=Plugin.data("abilities")
local effects=Plugin.data("effects")
local shieldMax=Plugin.data("attributes").shield.max
local names={mirror="Mirror",overload="Overload",repair="Recharge"}
local units,players,rivals={},{},{}
local warhead
local cues={}
local tracked={}

local function live(id)
    return id and id>0 and Entity.alive(id)
end

local function increase(actor,key,n)
    local row=Entity.get(actor,"Reactor")
    if row then Entity.set(actor,"Reactor",{[key]=row[key]+(n or 1)}) end
end

-- Admission applies equally to AI, trial casts and player commands.
local function shield_state(id,amount)
    local mirror=amount>=cfg.reflectCost and Tags.add or Tags.remove
    local charge=amount<shieldMax and Tags.add or Tags.remove
    mirror(id,"CanReflect","capacitor")
    charge(id,"CanCharge","capacitor")
end

Events.on("OnAttributeChanged",function(e)
    if e.name=="shield" and units[e.subject] and live(e.subject) then
        shield_state(e.subject,Attributes.get(e.subject,"shield"))
    end
end)

local function status(h,id,tick)
    local present=live(id) and vera.get(id,"Owner")==h
    local current=players[h]
    local function set(key,value)
        if current[key]~=value then
            current[key]=value
            View.set(key,value,h)
        end
    end
    local online=present and Tags.has(id,"Reflecting")
    local vented=present and Tags.has(id,"Vented")
    local capacity=present and Attributes.get(id,"shield") or 0
    local charge=present and Attributes.get(id,"charge") or 0
    set("shield",capacity)
    set("battery",charge)
    set("hull",present and vera.get(id,"Health") or 0)
    set("mirroring",online and 1 or 0)
    set("overheated",vented and 1 or 0)
    set("normal",present and not online and not vented and capacity>0 and 1 or 0)
    set("empty",present and not online and not vented and capacity==0 and 1 or 0)
    set("lost",present and 0 or 1)
    set("canMirror",present and not vented and charge>=skills.Mirror.cost.attributes.charge and capacity>=cfg.reflectCost and 1 or 0)
    set("canOverload",present and not online and charge>=skills.Overload.cost.attributes.charge and 1 or 0)
    set("canRepair",present and not vented and charge>=skills.Recharge.cost.attributes.charge and capacity<shieldMax and 1 or 0)
    -- Only public information in this revealed arena. Send on transitions.
    if tick and tick>=cfg.opening then
        local rival=rivals[h]
        local function broadcast(key,value)
            if current[key]~=value then
                current[key]=value
                View.set(key,value,rival)
            end
        end
        broadcast("rivalHull",current.hull)
        broadcast("rivalShield",capacity)
        broadcast("rivalNormal",present and not online and not vented and 1 or 0)
        broadcast("rivalMirror",current.mirroring)
        broadcast("rivalHot",current.overheated)
        broadcast("rivalLost",current.lost)
    end
end

-- The tank is usable outside the two hero slots, including a trial
-- spawn. Scoring, player controls and HUD belong to the pilots only.
Events.on("OnArchetype",function(e)
    if e.name~="Aegis" then return end
    units[e.subject]={owner=vera.get(e.subject,"Owner")}
    shield_state(e.subject,Attributes.get(e.subject,"shield"))
end)

local function equip(h,id)
    local player=players[h]
    if player.id then units[player.id]=nil end
    if Entity.archetype(id)~="Aegis" then assert(Entity.apply(id,"Aegis")) end
    player.id=id
    units[id].pilot=true
    View.set("strength",vera.get(id,"Strength"),h)
    View.set("rivalStrength",vera.get(id,"Strength"),rivals[h])
    View.set("effectEnd",nil,h)
    for command,name in pairs(names) do
        View.set("duration."..command,skills[name].cooldown,h)
        View.set("cooldown."..command,nil,h)
    end
    status(h,id)
    if player.robot then assert(AI.start(id,"Duel")) end
end

-- Buttons act on the sender's current hero. No client-supplied actor,
-- target, price or cooldown. After respawn the previous ID has no power.
for command,name in pairs(names) do
    Commands.register(command,{},function(e)
        local actor=Mode.actor(e.sender)
        if not live(actor) or vera.get(actor,"Owner")~=e.sender then return false end
        return Ability.cast(actor,name)
    end)
end

Events.on("OnAbilityCast",function(e)
    local entry=units[e.subject]
    if not entry then return end
    for command,name in pairs(names) do
        if name==e.name then
            increase(e.subject,command)
            if not entry.pilot then return end
            View.set("cooldown."..command,e.frame+skills[name].cooldown,entry.owner)
            local duration=effects[skills[name].effects[1]].duration
            if duration then View.set("effectEnd",e.frame+duration,entry.owner) end
        end
    end
end)

AI.register("Armed",function(_,frame) return frame>=cfg.opening end)
-- A revealed, one-on-one arena has one valid opponent. Follow the other
-- pilot across respawns without selecting a scenery unit or scanning the map.
AI.register("AcquirePilot",function(b)
    local owner=rivals[b.owner]
    local target=owner and Mode.actor(owner)
    b.target=live(target) and vera.get(target,"Owner")==owner and target or nil
    return b.target~=nil
end)
AI.register("LowShield",function(b) return Attributes.get(b.actor,"shield")<48 end)
local function inhibit(e)
    if units[e.subject] and e.frame<cfg.opening then return 0 end
end

-- Absorb only positive damage at the receiver, after armour. Never turn a
-- lethal overflow into a heal or spend charge on a shot that missed.
local function absorb(id,amount)
    local record=units[id]
    if not record or amount<=0 or vera.get(id,"Owner")~=record.owner or Tags.has(id,"Vented") then return amount end
    local spend=Attributes.get(id,"shield")
    if spend>amount then spend=amount end
    if spend<=0 then return amount end
    Attributes.add(id,"shield",-spend)
    increase(id,"absorbed",spend)
    cues[id]=record
    return amount-spend
end

local function protect(e)
    local residual=absorb(e.subject,e.previous)
    if residual~=e.previous then return residual end
end

local function intercept(e)
    if e.reflected then
        -- Count a confirmed flight reversal once, even on a long path.
        local shot=tracked[e.projectile]
        if shot and shot.actor==e.source and units[e.source] then
            increase(e.source,"outbound")
            tracked[e.projectile]=nil
        end
        return
    end
    local id=e.target
    local entry=units[id]
    if not e.canReflect or not entry or vera.get(id,"Owner")~=entry.owner or not Tags.has(id,"Reflecting") then return end
    if Attributes.get(id,"shield")<cfg.reflectCost then return end
    local dx=vera.get(e.projectile,"X")-vera.get(id,"X")
    local dy=vera.get(e.projectile,"Y")-vera.get(id,"Y")
    local dz=vera.get(e.projectile,"Z")-vera.get(id,"Z")
    if dx*dx+dy*dy+dz*dz>cfg.reflectRadius*cfg.reflectRadius then return end
    Attributes.add(id,"shield",-cfg.reflectCost)
    increase(id,"returned")
    tracked[e.projectile]={actor=id,untilFrame=e.frame+3}
    if entry.pilot then players[entry.owner].count=players[entry.owner].count+1 end
    cues[id]=entry
    entry.contact=vera.get(e.projectile,"Cell")
    return "reflect"
end

-- Killed is delivered after the victim ceases to be queryable. Its frozen
-- world position survives. Resolve an enemy-only blast once per pilot.
local function collapse(e)
    local entry=units[e.subject]
    if not entry then return end
    units[e.subject]=nil
    local h=entry.owner
    if entry.pilot then players[h].id=nil end
    local at=assert(vera.cell(e.x//256,e.y//256))
    Timeline.play("Collapse",{cell=at,owner=h})
    local victims,_,rc=vera.find{viewpoint=h,cell=at,radius=cfg.blastRadius*256,limit=128,
        where={{"Relation","==",2},{"Health",">",0}}}
    if rc==0 then
        for _,v in ipairs(victims) do
            if live(v) then
                -- Own module actions cannot re-enter BeforeDamage. Pay the
                -- shield once here, then send residual AP to the engine.
                local residual=absorb(v,cfg.blastDamage)
                if units[v] then increase(v,"blastHits") end
                if residual>0 then vera.action("Damage",v,{id=warhead,value=residual}) end
            end
        end
    end
    if not entry.pilot then return end
    local winner=rivals[h]
    View.set("enemyScore",Mode.score(winner)+1,h)
    Mode.award(winner,1)
end

Events.on("OnRespawn",function(e) equip(e.house,e.subject) end)
Events.on("OnTimelineKey",function(e)
    if e.status~=0 then Plugin.trace("miss."..e.timeline.."."..e.kind,e.status) end
end)

local function nearby(h,at)
    for _,xy in ipairs({{0,0},{1,0},{0,-1},{0,1},{-1,0},{2,0},{0,2},{-2,0},{0,-2}}) do
        local c=vera.offset_cell(at,xy[1],xy[2])
        local ref=c and Entity.spawn("Aegis",h,c)
        if live(ref) then return ref end
    end
    error("No room for an Aegis tank")
end

function on_start()
    Events.on("BeforeFire",inhibit,{type="APOC"})
    Events.on("BeforeDamage",protect,{type="APOC"})
    Events.on("OnKill",collapse,{type="APOC"})
    Events.on("OnOwnershipChanged",function(e)
        local record=units[e.subject]
        if record and vera.get(e.subject,"Owner")~=record.owner then
            if record.pilot then players[record.owner].id=nil end
            record.owner,record.pilot=vera.get(e.subject,"Owner"),false
            AI.stop(e.subject)
        end
    end,{type="APOC"})
    for _,kind in ipairs(cfg.projectiles) do
        Events.on("OnProjectileUpdate",intercept,{projectile=kind})
    end
    warhead=assert(vera.try_lookup("Warhead",cfg.warhead))
    local humans=vera.humans()
    assert(#humans>0 and #humans<=2,"Choose a duel map")
    local us,them=humans[1],humans[2]
    if not them then
        local enemy=vera.find{viewpoint=us,where={{"Relation","==",2},{"Health",">",0}},limit=1}
        them=vera.get(assert(enemy[1],"Requires an opponent"),"Owner")
        assert(vera.set(them,"ControlDomains",3)==0)
        Mode.join(them)
    end
    rivals[us],rivals[them]=them,us
    players[us]={count=0}
    players[them]={count=0,robot=not humans[2]}
    local first=vera.find{owner=us,type="APOC"}[1]
    if not first then
        local base=assert(vera.find{owner=us,limit=1}[1],"Requires starting units")
        first=nearby(us,vera.offset_cell(vera.get(base,"Cell"),3,0))
    end
    local second=vera.find{owner=them,type="APOC"}[1]
    if not second then second=nearby(them,vera.offset_cell(vera.get(first,"Cell"),7,0)) end
    Mode.hero(us,first)
    Mode.hero(them,second)
    equip(us,first)
    equip(them,second)
    View.set("start",cfg.opening)
end

function on_frame(tick)
    if tick==cfg.opening then
        View.set("start",nil)
        View.set("arena",1)
    end
    -- Some bullets skip a flight visit. Bound the confirmation window
    -- without retaining dead IDs or scanning units for pending effects.
    for id,shot in pairs(tracked) do
        if tick>shot.untilFrame then tracked[id]=nil end
    end
    for id,entry in pairs(cues) do
        if live(id) and units[id]==entry then
            if entry.contact then
                -- Decision callbacks cannot submit visual actions. Coalesce
                -- simultaneous catches into one cue without losing any fees.
                Timeline.play("Repel",{actor=id,cell=entry.contact})
                if entry.pilot then View.set("returns",players[entry.owner].count,entry.owner) end
                entry.contact=nil
                increase(id,"flashes")
            else
                vera.light(id,"small")
            end
        end
        cues[id]=nil
    end
    for h,player in pairs(players) do status(h,player.id,tick) end
end

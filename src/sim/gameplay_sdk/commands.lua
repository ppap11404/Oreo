-- The engine stamps the sending house. The packet contains only an intent:
-- version, plugin slot, target kind, command id, actor, target and one int32.
local controlled,eliminated={},{}
local target_id={none=0,cell=1,unit=2}
local relation_id={own=0,ally=1,enemy=2,neutral=3}
local function reject(p,sender,name,reason)
    mark(p,"reject."..name.."."..reason,sender)
    notify(p,"OnCommandRejected",{sender=sender,name=name,reason=reason,frame=frame})
end
local function live_unit(ref)
    if ref<=0 or ref>=(1<<46) then return false end
    local hp=vera.get(ref,"Health")
    return hp and hp>0
end
local function valid_unit(sender,target,relation,actor)
    if not live_unit(target) then return false end
    if vera.get(target,"Owner")==sender then
        return relation=="own" or relation=="friendly" or relation=="any"
    end
    if relation=="own" then return false end
    local at=vera.get(target,"Cell")
    if not at then return false end
    local filters={{"Visible","==",1}}
    if relation~="any" then
        filters[2]={"Relation","==",relation_id[relation=="friendly" and "ally" or relation]}
    end
    local found=vera.find{cell=at,width=1,height=1,limit=256,viewpoint=actor or sender,where=filters}
    for _,candidate in ipairs(found) do
        if candidate==target then return true end
    end
    return false
end
local function accept(p,sender,name,kind,actor,target,arg)
    if ending or p.disabled then return end
    local spec=p.commands[name]
    if not spec then return end
    local function no(reason) reject(p,sender,name,reason) end
    if eliminated[sender] then return no("eliminated") end
    if spec.kind~=kind or arg<spec.min or arg>spec.max then return no("schema") end
    local owner=sender
    if spec.actor then
        if not live_unit(actor) or vera.get(actor,"Owner")~=sender then return no("actor") end
        if controlled[sender] and controlled[sender]~=actor then return no("control") end
        if spec.type and vera.get(actor,"Type")~=spec.type then return no("type") end
        owner=actor
    elseif actor~=0 then return no("actor") end
    local cell=0
    if kind==2 then
        if not valid_unit(sender,target,spec.relation) then return no("unit") end
        cell=vera.get(target,"Cell")
    elseif kind==1 then
        if not vera.cell_xy(target) or not vera.get(target,"LandType") then return no("cell") end
        cell=target
    elseif target~=0 then return no("target") end
    if spec.range then
        local at=vera.get(actor,"Cell")
        local distance=at and cell and vera.distance(at,cell)
        if not distance or distance>spec.range*256 then return no("range") end
    end
    if (spec.until_tick[owner] or 0)>frame then return no("cooldown") end
    local e={sender=sender,name=name,actor=actor,target=target,cell=cell,arg=arg,frame=frame}
    if spec.validate and not call(p,spec.validate,copy(e)) then return no("condition") end
    if call(p,spec.run,e)==false then return no("declined") end
    if p.disabled then return end
    mark(p,"command."..name,actor)
    if spec.cooldown>0 then
        local due=frame+spec.cooldown
        spec.until_tick[owner]=due
        publish(owner,p.id..":cooldown."..name,due)
        schedule(p,spec.cooldown,nil,function()
            if spec.until_tick[owner]==due then
                spec.until_tick[owner]=nil
                publish(owner,p.id..":cooldown."..name,nil)
            end
        end)
    end
end
function on_message(sender,packet)
    if #packet<27 or packet:sub(1,3)~="OG\1" then return end
    local index,kind,len,actor,target,arg=string.unpack("<BBBi8i8i4",packet,4)
    local p=plugins[index]
    if not p or len+26~=#packet then return end
    local name=packet:sub(27)
    if not key(name) then return end
    frame=vera.frame()
    accept(p,sender,name,kind,actor,target,arg)
end
extensions[#extensions+1]={install=function(p,env)
    p.commands={}
    env.Commands={}
    function env.Commands.register(name,opts,fn)
        assert(key(name) and not p.commands[name] and type(fn)=="function" and not started,"invalid or late command")
        opts=opts or {}
        local spec={run=fn,kind=target_id[opts.target or "none"],actor=opts.actor==true,
            relation=opts.relation or "any",min=opts.min or 0,max=opts.max or 0,
            range=opts.range,until_tick={},cooldown=opts.cooldown or 0,validate=opts.validate}
        if opts.type then spec.actor=true spec.type=assert(vera.type_ref(opts.type)) end
        assert(spec.kind and integer(spec.min,-0x80000000,0x7fffffff) and integer(spec.max,spec.min,0x7fffffff),"bad command schema")
        assert(not spec.range or (spec.actor and spec.kind~=0 and integer(spec.range,0,512)),"bad command range")
        assert(integer(spec.cooldown,0,1000000),"invalid cooldown")
        assert(spec.relation=="any" or spec.relation=="friendly" or relation_id[spec.relation],"invalid relation")
        p.commands[name]=spec
        -- Bind schema and slot together. The local HUD may have been reloaded
        -- from a different directory order while this VM kept its old slots.
        -- Only the full positive int32 domain can accept a viewer handle.
        -- A narrower scalar range would test the hidden stable id against
        -- min/max after translation and leak prior births via the cooldown.
        local objectArg=spec.min<=1 and spec.max==0x7fffffff
        publish(-1,p.id..":cmd."..name,(p.index<<8) | spec.kind |
            (spec.actor and 4 or 0) | (objectArg and 8 or 0))
        publish(-1,p.id..":duration."..name,spec.cooldown)
    end
end}

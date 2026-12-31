-- Dynamic, ordered objective ledger. Each row uses one scalar view field:
-- state * 1000000 + value. UI pages and collapse state are purely local.
local book=assert(Plugin.data("hud"))
local defs=assert(book.goals)
local tick=book.frameMs or 32
assert(type(tick)=="number" and tick%1==0 and tick>=1 and tick<=1000,"invalid frame duration")
local byId,rows={},{}
local revision=0
local icons={move=true,guard=true,escort=true,rescue=true,attack=true,radio=true}
local states={hidden=0,active=1,done=2,failed=3}
assert(#defs>=1 and #defs<=20,"expected 1..20 objective definitions")
for i,d in ipairs(defs) do
    assert(type(d.id)=="string" and #d.id<=48 and d.id:match("^[a-zA-Z][%w_.%-]*$") and not byId[d.id],"duplicate or invalid objective")
    assert(type(d.title)=="string" and #d.title>0 and (utf8.len(d.title) or 100)<=9,"objective title length")
    assert(d.kind=="main" or d.kind=="side","objective kind must be main or side")
    if d.waypoint~=nil then
        assert(type(d.waypoint)=="number" and d.waypoint%1==0 and d.waypoint>=0
               and d.waypoint<=2147483647,"invalid objective waypoint")
    end
    assert(not d.hint or #d.hint<=512,"objective hint too long")
    local pin=d.marker
    if pin then
        assert(d.waypoint and type(pin)=="table" and icons[pin.icon or "move"],"invalid marker at "..d.id)
        local name=pin.text or d.title
        assert(type(name)=="string" and name:match("%S") and not name:match("%c")
            and (utf8.len(name) or 100)<=(pin.progress and 5 or 14),"bad marker caption at "..d.id)
        assert(not pin.color or pin.color:match("^#%x%x%x%x%x%x$"),"bad marker color at "..d.id)
        assert(pin.edge==nil or type(pin.edge)=="boolean","bad marker edge at "..d.id)
        assert(pin.progress==nil or (type(pin.progress)=="boolean" and (not pin.progress or d.max)),
               "marker progress requires a max at "..d.id)
        assert(not pin.lift or (type(pin.lift)=="number" and pin.lift%1==0 and pin.lift>=0 and pin.lift<=180),
               "bad marker height at "..d.id)
    end
    local m=d.max or 1
    assert(type(m)=="number" and m%1==0 and m>=1 and m<1000000,"objective max must be 1..999999")
    assert(not d.timer or (d.max and not d.manual and m<=359999),"timer needs a duration and automatic completion")
    byId[d.id]=i
    rows[i]={state="hidden",value=0,max=m}
end
local function get(id)
    return rows[assert(byId[id],"unknown objective "..tostring(id))]
end
local function change(req)
    local id,op=req.id,req.op
    local r=get(id)
    local i=byId[id]
    local d=defs[i]
    local value=req.value
    local previous,old=r.state,r.value
    if op=="start" or op=="restart" then
        if op=="start" and previous~="hidden" then return false end
        r.state="active"
        r.value=d.timer and r.max or 0
        if d.timer then r.deadline=vera.frame()+(r.max*1000+tick-1)//tick end
    elseif op=="hide" then
        r.state,r.value,r.deadline="hidden",0,nil
    elseif previous~="active" then
        return false
    elseif op=="done" or op=="failed" then
        r.state=op
        r.deadline=nil
        if op=="done" and not d.manual then r.value=d.timer and 0 or r.max end
    elseif op=="set" or op=="add" then
        assert(type(value)=="number" and value%1==0 and value>=-999999 and value<=999999,"invalid progress")
        if d.timer and not req.clock then return false end
        if op=="add" then value=r.value+value end
        r.value=value<0 and 0 or (value>r.max and r.max or value)
        if not d.manual then
            if d.timer and r.value==0 then
                r.state=d.failOnTimeout and "failed" or "done"
                r.deadline=nil
            elseif not d.timer and r.value==r.max then r.state="done" end
        end
    else
        error("unknown objective operation "..tostring(op))
    end
    if r.state~=previous or r.value~=old then
        View.set("row"..i,states[r.state]*1000000+r.value)
        revision=revision%2147483646+1
        View.set("revision",revision)
        Events.emit("changed",{id=id,state=r.state,previous=previous,value=r.value,max=r.max,frame=vera.frame()})
    end
    return true
end
Plugin.provide("change",function(req) req.clock=nil return change(req) end)
Plugin.provide("get",get)
Plugin.provide("has",function(id) return byId[id]~=nil end)
-- Use only the mission's bindings, never a handle provided by a player.
-- A zero binding returns the pointer to its authored waypoint.
local tracked={}
Plugin.provide("track",function(req)
    local i=assert(byId[req.id],"unknown objective")
    if not defs[i].marker then return false end
    local unit=req.unit or 0
    assert(type(unit)=="number" and unit%1==0 and unit>=0 and unit<=0x7fffffff,"invalid marker subject")
    if tracked[i]~=unit then
        tracked[i]=unit
        View.object("track"..i,unit)
    end
    return true
end)
-- The view can be folded, paged or reordered. Resolve the stable definition
-- index on the simulation side instead of accepting a cell from the HUD.
local focusSerial=0
Commands.register("focus",{min=1,max=20},function(e)
    local d=defs[e.arg]
    if e.sender~=vera.humans()[1] or not d or not d.waypoint or rows[e.arg].state=="hidden" then
        return false
    end
    local point=vera.waypoint(d.waypoint)
    if not point or point<0 then return false end
    -- The stock JumpCamera action only accepts a waypoint. Send a one-shot
    -- local camera request to the player instead, using a living owned unit if valid.
    local unit=tracked[e.arg] or 0
    if rows[e.arg].state~="active" or unit==0 or vera.get(unit,"Owner")~=e.sender
       or (vera.get(unit,"Health") or 0)<=0 then unit=0 end
    focusSerial=focusSerial%2147483646+1
    View.set("focusRow",e.arg,e.sender)
    View.object("focusActor",unit,e.sender)
    View.set("focusSerial",focusSerial,e.sender)
    return true
end)
function on_frame(t)
    for i,r in ipairs(rows) do
        if r.deadline then
            local left=((r.deadline-t)*tick+999)//1000
            if r.value~=left then change{id=defs[i].id,op="set",value=left,clock=true} end
        end
    end
end

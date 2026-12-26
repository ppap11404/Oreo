-- Fixed-point modifiers. Percentages use basis points, so +1500 is +15%.
-- Attribute instances are created lazily. A full mana pool has no timer.
local function clamp(n,lo,hi)
    if n<lo then return lo elseif n>hi then return hi else return n end
end
local function number(n)
    assert(integer(n,-1000000000,1000000000),"attribute out of range")
    return n|0
end
local function attributes(p,env,data)
    local defs,rows,objects,index={},{},{},{}
    local A={}
    -- Attribute rows own exactly one modifier each. A decision is read-only
    -- towards the engine, so flush changes from decisions in the next tick.
    local pending,handles={},{}
    local function unbind(row)
        if row.handle then
            vera.unmodify(row.handle)
            handles[row.handle],row.handle=nil,nil
        end
    end
    local function bind(row)
        if not row.property then return end
        if in_decision or frame==0 and not started then
            pending[row.ref]=pending[row.ref] or {}
            pending[row.ref][row.name]=row
            return
        end
        unbind(row)
        local extra=row.property=="WeaponRangeExtra"
        if row.value==(extra and 0 or 10000) or (vera.get(row.ref,"Health") or 0)<=0 then return end
        local value=extra and row.value or row.value*65536//10000
        local handle,rc=vera.modify(row.ref,row.property,extra and "add" or "multiply",value,-1)
        if rc~=0 or not handle then error("attribute binding refused: "..row.name.." status "..rc) end
        row.handle=handle
        handles[handle]=row
        p.acquiring[handle]=nil
    end
    p.has_bindings=function() return next(pending)~=nil end
    p.has_attributes=function() return #objects>0 end
    p.flush_bindings=function()
        local work=pending
        pending={}
        for ref,entries in sorted_pairs(work) do
            for k,row in sorted_pairs(entries) do
                if rows[ref] and rows[ref][k]==row then bind(row) end
            end
        end
    end
    p.unbind_all=function()
        for _,handle in ipairs(ordered(handles)) do unbind(handles[handle]) end
    end
    env.Attributes=A
    function A.define(name,def)
        assert(key(name) and not defs[name] and type(def)=="table","invalid attribute "..tostring(name))
        local lo,hi=number(def.min or 0),number(def.max or 100)
        local initial,regen,period=number(def.initial or lo),number(def.regen or 0),number(def.period or 15)
        local scope=def.scope or "unit"
        assert(scope=="unit" or scope=="house" or scope=="global","invalid scope")
        assert(lo<=initial and initial<=hi and period>0,"invalid attribute bounds")
        defs[name]={min=lo,max=hi,initial=initial,regen=regen,period=period,scope=scope}
    end
    for name,def in sorted_pairs(data.attributes or {}) do A.define(name,def) end
    local function output(row)
        local d=row.def
        local n=(row.base+row.flat)*(10000+clamp(row.percent,-10000,1000000))//10000+row.final
        return clamp(n,d.min,d.max)
    end
    local refresh
    local function recover(row)
        local d=row.def
        if row.timer or d.regen==0 or d.regen>0 and row.base>=d.max or d.regen<0 and row.base<=d.min then return end
        row.timer=schedule(p,d.period,nil,function()
            row.timer=nil
            row.base=clamp(row.base+d.regen,d.min,d.max)
            refresh(row,"regen")
        end)
    end
    refresh=function(row,reason)
        local value,old=output(row),row.value
        row.value=value
        recover(row)
        if old==value then return value end
        bind(row)
        publish(row.ref,p.id..":attr."..row.name,value)
        if old~=nil then
            notify(p,"OnAttributeChanged",{name=row.name,subject=row.ref,previous=old,value=value,reason=reason,frame=frame})
        end
        return value
    end
    local function instance(ref,name)
        local def=assert(defs[name],"undefined attribute "..tostring(name))
        assert(integer(ref,0,(1<<48)-1) and (def.scope=="global" and ref==0
            or def.scope=="unit" and ref>0 and ref<(1<<46)
            or def.scope=="house" and ref>=(1<<47)),"wrong attribute scope")
        local set=rows[ref]
        if not set then
            set={}
            rows[ref]=set
            if def.scope=="unit" then
                objects[#objects+1]=ref
                index[ref]=#objects
            end
        end
        if not set[name] then
            set[name]={def=def,ref=ref,name=name,property=(data.statBindings or {})[name],mods={},base=def.initial,flat=0,percent=0,final=0,count=0}
            publish(ref,p.id..":max."..name,def.max)
            refresh(set[name],"init")
        end
        return set[name]
    end
    function A.get(ref,name) return instance(ref,name).value end
    function A.base(ref,name) return instance(ref,name).base end
    function A.set(ref,name,value)
        local row=instance(ref,name)
        row.base=clamp(number(value),row.def.min,row.def.max)
        return refresh(row,"set")
    end
    function A.add(ref,name,delta)
        local row=instance(ref,name)
        row.base=clamp(row.base+number(delta),row.def.min,row.def.max)
        return refresh(row,"add")
    end
    local function remove(row,source)
        local m=row.mods[source]
        if not m then return false end
        if m.timer then cancel(p,m.timer) end
        row[m.kind]=row[m.kind]-m.value
        row.mods[source]=nil
        row.count=row.count-1
        publish(row.ref,p.id..":mod."..row.name.."."..m.kind.."."..source,nil)
        return true
    end
    function A.remove(ref,name,source)
        local row=rows[ref] and rows[ref][name]
        if not row then return false end
        if not remove(row,source) then return false end
        refresh(row,"remove")
        return true
    end
    function A.modify(ref,name,source,kind,value,duration)
        assert(key(source) and (kind=="flat" or kind=="percent" or kind=="final"),"invalid modifier")
        local row=instance(ref,name)
        value=number(value)
        remove(row,source)
        assert(row.count<64,"modifier limit")
        local m={kind=kind,value=value}
        row.mods[source]=m
        row.count=row.count+1
        row[kind]=row[kind]+value
        if duration then
            m.timer=schedule(p,duration,nil,function()
                if remove(row,source) then refresh(row,"expire") end
            end)
        end
        publish(ref,p.id..":mod."..name.."."..kind.."."..source,value)
        return refresh(row,"modify")
    end
    function A.inspect(ref,name)
        local row=instance(ref,name)
        return {value=row.value,base=row.base,min=row.def.min,max=row.def.max,
            flat=row.flat,percent=row.percent,final=row.final,sources=copy(row.mods)}
    end
    function A.clear(ref)
        assert(not in_decision,"clear attributes outside a decision")
        local set=rows[ref]
        if not set then return end
        for name,row in sorted_pairs(set) do
            unbind(row)
            if row.timer then cancel(p,row.timer) end
            for _,source in ipairs(ordered(row.mods)) do remove(row,source) end
            publish(ref,p.id..":max."..name,nil)
            publish(ref,p.id..":attr."..name,nil)
        end
        rows[ref]=nil
        local i=index[ref]
        if i then
            local last=table.remove(objects)
            if ref~=last then objects[i]=last index[last]=i end
            index[ref]=nil
        end
    end
    -- Bounded stale reference sweep, only for units that have attributes.
    local cursor=1
    p.sweep=function()
        if #objects==0 then return end
        for i=1,8 do
            if cursor>#objects then cursor=1 break end
            local ref=objects[cursor]
            local hp,status=vera.get(ref,"Health")
            if status==1 or hp and hp<=0 then A.clear(ref) else cursor=cursor+1 end
        end
    end
end
extensions[#extensions+1]={install=attributes,tick=function(tick)
    for _,p in ipairs(plugins) do
        if not p.disabled then
            if p.has_bindings() then call(p,p.flush_bindings) end
            if tick%15==0 and p.has_attributes() then call(p,p.sweep) end
        end
    end
end}

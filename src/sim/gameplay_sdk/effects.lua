-- Timed grants own both the exact modifier and the exact tag sources they
-- add. Removing a stack can never clear a grant from another ability.
locals.OnEffectApplied,locals.OnEffectRemoved=true,true
local function effect_sdk(p,env,data)
    local definitions=data.effects or {}
    local E,slots,handles,serial,warheads={},{},{},0,{}
    env.Effect=E
    local skipped=0
    local function cue(name,source,target,at,owner)
        if not name then return end
        -- Automatic cues are cosmetic. Saturation must not interrupt a
        -- paid cast, its remaining targets or the plugin that owns it.
        if not p.timeline_room() then
            skipped=skipped+1
            publish(-1,p.id..":skippedCues",skipped)
            if skipped==1 or skipped%128==0 then mark(p,"cue.busy."..name,skipped) end
            return
        end
        local ctx={cell=at,owner=owner}
        if env.Entity.alive(source) then ctx.actor=source end
        if env.Entity.alive(target) then ctx.target=target end
        return env.Timeline.play(name,ctx)
    end
    p.cue=cue
    local function forget(record,reason)
        if not handles[record.id] then return false end
        local ref,name=record.ref,record.name
        handles[record.id]=nil
        if record.timer then cancel(p,record.timer) end
        local byName=slots[ref]
        local rows=byName[name]
        for i,r in ipairs(rows) do if r==record then table.remove(rows,i) break end end
        if #rows==0 then byName[name]=nil end
        if not next(byName) then slots[ref]=nil p.track_effects(ref,false) end
        local d=definitions[name]
        if d.kind=="modifier" then env.Attributes.remove(ref,d.attribute,record.token) end
        for _,tag in ipairs(d.tags or {}) do env.Tags.remove(ref,tag,record.token) end
        publish(ref,p.id..":stacks."..name,#rows>0 and #rows or nil)
        notify(p,"OnEffectRemoved",{subject=ref,name=name,id=record.id,source=record.source,
            frame=frame,reason=reason,stacks=#rows})
        return true
    end
    local function purge(ref,name,reason)
        local rows=slots[ref] and slots[ref][name]
        local n=rows and #rows or 0
        for i=n,1,-1 do forget(rows[i],reason) end
        return n
    end
    function E.count(ref,name)
        return slots[ref] and slots[ref][name] and #slots[ref][name] or 0
    end
    function E.remove(id)
        if not handles[id] then return false end
        return batch(p,forget,handles[id],"remove")
    end
    function E.dispel(target,name) return batch(p,purge,target,name,"dispel") end
    function E.inspect(id)
        local r=handles[id]
        if r then return {id=id,source=r.source,subject=r.ref,name=r.name,remaining=r.due-frame} end
    end
    local apply
    local function advance(record)
        if not handles[record.id] then return end
        local ref=record.ref
        if not env.Entity.alive(ref) then forget(record,"dead") return end
        local d=definitions[record.name]
        if d.period and frame>=record.nextTick and frame<=record.due then
            for _,child in ipairs(d.effects) do
                if not env.Entity.alive(ref) then break end
                apply(child,record.source,ref,record.factor)
            end
            record.nextTick=record.nextTick+((frame-record.nextTick)//d.period+1)*d.period
        end
        if frame>=record.due then forget(record,"expire") return end
        local nextFrame=record.due
        if d.period and record.nextTick<nextFrame then nextFrame=record.nextTick end
        record.timer=schedule(p,nextFrame-frame,nil,function() batch(p,advance,record) end)
    end
    local function attach(name,d,source,target,factor)
        local list=slots[target] and slots[target][name]
        if list and #list>0 then
            if d.policy=="ignore" then return nil,"active" end
            if d.policy~="stack" then purge(target,name,"refresh")
            elseif #list>=(d.maxStacks or 1) then forget(list[1],"replace") end
        end
        serial=serial+1
        local r={id=serial,token="sdk.fx."..serial,name=name,ref=target,source=source,
            due=frame+d.duration,nextTick=frame+(d.period or d.duration),factor=factor}
        if not slots[target] then p.track_effects(target,true) end
        local byName=slots[target] or {}
        local rows=byName[name] or {}
        rows[#rows+1]=r
        slots[target],byName[name],handles[serial]=byName,rows,r
        if d.kind=="modifier" then env.Attributes.modify(target,d.attribute,r.token,d.operation,d.value) end
        for _,tag in ipairs(d.tags or {}) do env.Tags.add(target,tag,r.token) end
        publish(target,p.id..":stacks."..name,#rows)
        advance(r)
        return r.id
    end
    function apply(name,source,target,factor)
        local d=assert(definitions[name],"unknown effect "..tostring(name))
        if not env.Entity.alive(target) then return nil,"target" end
        local at=vera.get(target,"Cell")
        local live=env.Entity.alive(source)
        local owner=live and vera.get(source,"Owner") or 0
        local handle=0
        local kind=d.kind
        if kind=="damage" or kind=="heal" then
            local amount=d.value
            if d.scale and live then
                amount=amount+env.Attributes.get(source,d.scale.attribute)*d.scale.factor//10000
            end
            amount=clamp(amount*factor//10000,0,1000000000)
            local rc
            if kind=="damage" then
                local warhead=warheads[d.warhead]
                if not warhead then return nil,"warhead" end
                local _,status=vera.action("Damage",target,{other=live and source or 0,id=warhead,value=amount})
                rc=status
            else
                local _,status=vera.action("Heal",target,{value=amount})
                rc=status
            end
            if rc~=0 then return nil,"status."..rc end
        elseif kind=="attribute" then
            env.Attributes.add(target,d.attribute,d.value)
        elseif kind=="dispel" then
            purge(target,d.effect,"dispel")
        elseif kind~="cue" then
            local why
            handle,why=attach(name,d,source,target,factor)
            if not handle then return nil,why end
        end
        cue(d.cue,source,target,at,owner)
        notify(p,"OnEffectApplied",{name=name,subject=target,source=source or 0,
            id=handle,frame=frame,stacks=E.count(target,name)})
        return handle
    end
    function E.apply(name,source,target)
        assert(not in_decision,"effects must run outside a decision")
        return batch(p,apply,name,source,target,10000)
    end
    p.apply_effect=apply
    p.resolve_effects=function()
        for name,d in sorted_pairs(definitions) do
            if d.kind=="damage" then
                warheads[d.warhead]=assert(vera.try_lookup("Warhead",d.warhead),p.id.." missing warhead "..d.warhead.." for "..name)
            end
        end
    end
    p.forget_effects=function(ref)
        if slots[ref] then
            for _,name in ipairs(ordered(slots[ref])) do batch(p,purge,ref,name,"dead") end
        end
    end
end
extensions[#extensions+1]={install=effect_sdk}

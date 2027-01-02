-- Synchronous scalar decisions use the engine's decision pool.
-- Ordinary gameplay notifications are delivered after the simulation event.
local decide, publish, trace, release = _sdk_decide, _sdk_publish, _sdk_trace, _sdk_off
_sdk_decide, _sdk_publish, _sdk_trace, _sdk_off = nil, nil, nil, nil
local decisions, deferred, in_decision = {}, {}, false
local releasing={}
local decision_ids={
    BeforeDamage=1000, BeforeDeath=1003, BeforeProduction=1032, BeforeDefeat=1033,
    BeforeOrder=1034, OnProjectileUpdate=1036, BeforeFire=1044, BeforeRetaliate=1045,
    BeforeDeploy=1050, IdleMission=1060, ProductionAllowed=1031
}
local engine_ids={
    OnShieldBroken="ShieldBroken",
    OnProductionComplete="ProductionComplete", AfterDamage="TakeDamage", OnKill="Killed", AfterFire="Fire", OnBirth="Birth",
    OnOrder="Commanded", OnOwnershipChanged="HouseTransferred", OnDetonate="Detonated",
    OnTargetChanged="TargetChanged", OnPromotion="Promoted", OnDeploy="Deployed",
    OnOrderRefused="OrderRefused", OnSuperWeapon="SuperWeaponLaunched"
}
local locals={OnAttributeChanged=true,OnResourceChanged=true,OnMatchEnd=true,
    OnScoreChanged=true,OnCommandRejected=true}
local function notify(p,name,value)
    if p.disabled then return end
    local handlers=p.listeners[name]
    if not handlers then return end
    if p.batch then
        assert(#p.batch<1024,"too many events in one transaction")
        p.batch[#p.batch+1]={name,value}
        return
    end
    if in_decision then
        assert(#deferred<1024,"deferred event limit")
        deferred[#deferred+1]={p,name,copy(value)}
        return
    end
    -- Only dispatch subscriptions that existed when this delivery began.
    -- Handlers can unsubscribe themselves or a neighbour and emit recursively.
    local h,limit=handlers.first,p.next_listener
    while h and h.id<=limit do
        if h.fn then call(p,h.fn,copy(value)) end
        h=h.after
    end
end
-- A listener must never see a half-debited ledger or a partial stack.
-- The caller owns simulation validation before this notification barrier.
local function batch(p,fn,...)
    if p.batch then return fn(...) end
    local queue={}
    p.batch=queue
    local value,reason=fn(...)
    p.batch=nil
    for _,item in ipairs(queue) do notify(p,item[1],item[2]) end
    return value,reason
end
local function listen(p,name,fn)
    local handlers=p.listeners[name] or {}
    p.listeners[name]=handlers
    local h={id=p.next_listener,fn=fn,before=handlers.last}
    if h.before then h.before.after=h else handlers.first=h end
    handlers.last=h
    return function()
        if h.before then h.before.after=h.after else handlers.first=h.after end
        if h.after then h.after.before=h.before else handlers.last=h.before end
        if not handlers.first then p.listeners[name]=nil end
        -- An in-flight walk may still need the forward link. Drop the
        -- closure immediately, including any state captured from the game.
        h.fn,h.before=nil,nil
    end
end
local function mark(p,name,who)
    trace(tostring(frame).." "..p.id.." "..name.." "..tostring(who or 0))
end
local function subscribe(p,name,fn,opt)
    if locals[name] then return listen(p,name,fn) end
    local host_name=engine_ids[name]
    if host_name then
        local handle,rc=vera.on(host_name,function(e)
            if p.disabled then return end
            frame=e.frame
            e.name=name
            mark(p,name,e.subject)
            call(p,fn,e)
        end,opt)
        assert(handle,p.id.." "..name.." needs target or type, status "..rc)
        return function() vera.off(handle) end,handle
    end
    if name=="OnEnterArea" or name=="OnLeaveArea" then
        local kind=name=="OnEnterArea" and "AreaEnter" or "AreaLeave"
        local handle,rc=watch(p,assert(opt.area,"expected area"),function(e)
            if p.disabled then return end
            if e.name==kind then
                frame=e.frame
                e.name=name
                mark(p,name,e.subject)
                call(p,fn,e)
            elseif e.name=="AreaIncomplete" then
                trace(p.id.." incomplete area; narrow filters")
            end
        end,opt.interval or 1,opt.frames)
        assert(handle,p.id.." "..name.." status "..rc)
        return function() vera.off(handle) end,handle
    end
    local kind=decision_ids[name]
    assert(kind,"unknown event "..tostring(name))
    local target=opt.target
    if opt.type then target=assert(vera.type_ref(opt.type)) end
    if opt.projectile then
        local id=assert(vera.try_lookup("Projectile",opt.projectile))
        target=(1<<48) | (3<<32) | id
    end
    if kind==1033 then target=0 end
    assert(target,"expected event type or target")
    local handle,rc=decide(kind,target)
    assert(handle,p.id.." "..name.." status "..rc)
    decisions[handle]={p=p,fn=fn,name=name}
    return function()
        if not decisions[handle] then return end
        -- A decision is read-only. Stop dispatch immediately, but retain a
        -- durable reference until a writable frame can free its native slot.
        if in_decision then releasing[handle]=true else release(handle) end
        decisions[handle]=nil
    end,handle
end

function on_decide(e,native,previous)
    local h=decisions[e.trigger]
    if not h or h.p.disabled then return end
    frame=e.frame
    e.name,e.native,e.previous=h.name,native,previous
    -- RFLT is an internal scalar reply on the native Lua path. The host
    -- computes eligibility. Only the first responding listener may pay.
    local reflectable=h.name=="OnProjectileUpdate" and e.value2==1 and previous==0
    if h.name=="OnProjectileUpdate" then
        e.age=e.value
        e.canReflect,e.reflected=reflectable,e.value2==-1
        e.source,e.target=e.other,vera.get(e.subject,"Target") or 0
    end
    in_decision=true
    local answer=call(h.p,h.fn,e)
    in_decision=false
    if h.name=="OnProjectileUpdate" then
        -- A later flight step must not resurrect an intercepted round or
        -- cancel a paid reflection/deflection.
        if previous==0x52464c54 or previous==0x494e5443 or previous==0x41495242
           or previous>>48==0x4446 then return end
        if previous==0 and answer=="intercept" then return 0x494e5443 end
        if previous==0 and answer=="airburst" then return 0x41495242 end
        if previous==0 and type(answer)=="table" and answer.deflect then
            local x,y,speed=answer.dx,answer.dy,answer.speed
            if integer(x,-32768,32767) and integer(y,-32768,32767) and integer(speed,1,1024) then
                return 0x4446000000000000 | (speed<<32) | ((x & 65535)<<16) | (y & 65535)
            end
        end
        if reflectable and answer=="reflect" then return 0x52464c54 end
        if type(answer)=="table" then return answer end
        return
    end
    if answer==nil then return end
    if type(answer)=="boolean" then return answer and 1 or 0 end
    if not integer(answer,-0x80000000,0x7fffffff) then disable(h.p,1) return end
    return answer
end

-- Passive hooks can fault inside a read-only decision. Defer disposal of
-- the underlying engine handles until an ordinary frame callback.
retire=function(p,why)
    publish(-1,p.id..":disabled",why)
    publish(-1,p.id..":failedAt",frame)
    mark(p,"suspended",why)
    p.cleanup=true
    p.records(9)
end
local function dispose(p)
    p.cleanup=nil
    for _,id in ipairs(ordered(p.unsub)) do p.unsub[id]() p.unsub[id]=nil end
    for _,h in ipairs(ordered(p.raw)) do vera.off(h) end
    for _,name in ipairs(ordered(p.commands)) do publish(-1,p.id..":cmd."..name,nil) end
    p.raw,p.listeners,p.commands={},{},{}
    p.unbind_all()
    -- Revoke raw modifiers and any subscriptions interrupted during
    -- handoff from the host to their regular SDK owners.
    -- Removal is idempotent if the interrupt landed at the final handoff.
    for _,h in ipairs(ordered(p.owned)) do
        if p.owned[h]==modifier_handle then
            vera.unmodify(h)
        elseif h<0 then
            vera.off(h)
        else
            if vera.off(h)==1 then release(h) end
            decisions[h]=nil
        end
        p.owned[h]=nil
    end
    p.drop_timers()
end
extensions[#extensions+1]={
    install=function(p,env)
        p.listeners,p.unsub,p.next_listener={},{},0
        p.mark=function(name,ref) mark(p,name,ref) end
        local E={}
        env.Events=E
        function E.on(name,fn,opt)
            assert(type(fn)=="function","expected event function")
            p.next_listener=p.next_listener+1
            local id=p.next_listener
            local undo,h=subscribe(p,name,fn,opt or {})
            p.unsub[id]=undo
            if h then p.owned[h]=nil end
            return id
        end
        function E.off(id)
            if not p.unsub[id] then return false end
            p.unsub[id]()
            p.unsub[id]=nil
            return true
        end
        function E.listen(source,name,fn)
            assert((source==p.id or p.requires[source]) and key(name) and type(fn)=="function","bad custom listener")
            p.next_listener=p.next_listener+1
            local id=p.next_listener
            p.unsub[id]=listen(p,source..":"..name,fn)
            return id
        end
        function E.emit(name,data)
            assert(key(name),"bad event name")
            for _,target in ipairs(plugins) do notify(target,p.id..":"..name,data) end
        end
        local state={}
        env.State={
            set=function(k,v) assert(key(k),"invalid state key") state[k]=copy(v) end,
            get=function(k,default)
                if state[k]==nil then return copy(default) end
                return copy(state[k])
            end,
            snapshot=function() return copy(state) end,
            restore=function(values)
                assert(type(values)=="table","expected a state table")
                for k in next,values do assert(key(k),"invalid state key") end
                state=copy(values)
            end
        }
        env.View={
            set=function(name,value,scope)
                assert(key(name) and (value==nil or integer(value,-0x7fffffff,0x7fffffff)),"bad view value")
                assert(integer(scope or 0,0,(1<<48)-1),"bad view scope")
                publish(scope or 0,p.id..":"..name,value)
            end,
            -- Only the simulation can label a value as an object. The
            -- marker is outside the alphabet accepted by View.set.
            object=function(name,value,scope)
                assert(key(name) and (value==nil or integer(value,0,0x7fffffff)),"bad view object")
                assert(integer(scope or 0,0,(1<<48)-1),"bad view scope")
                publish(scope or 0,p.id..":@"..name,value)
            end
        }
        publish(-1,p.id..":budget",p.budget)
    end,
    tick=function()
        if next(releasing) then
            for _,h in ipairs(ordered(releasing)) do release(h) releasing[h]=nil end
        end
        for _,p in ipairs(plugins) do if p.cleanup then dispose(p) end end
        local queue=deferred
        deferred={}
        for _,item in ipairs(queue) do
            if ending then return end
            notify(item[1],item[2],item[3])
        end
    end,
    finish=function(tick)
        for _,p in ipairs(plugins) do
            if p.used>p.high then p.high=p.used end
            p.total=p.total+p.used
            p.samples=p.samples+1
            if tick%10==0 or tick<=2 or p.cleanup then
                publish(-1,p.id..":ops",p.total//p.samples)
                publish(-1,p.id..":maxFrame",p.high)
                publish(-1,p.id..":peak",p.peak)
                publish(-1,p.id..":calls",p.calls)
                if p.measure_ai and not p.disabled then p.measure_ai() end
                p.total,p.samples,p.calls=0,0,0
            end
            p.used=0
        end
    end
}

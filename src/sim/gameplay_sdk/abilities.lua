-- Synchronized casts from the UI, AI and script entry all take the same
-- admission path. Client packets cannot grant abilities or choose costs.
for _,name in ipairs({"OnAbilityCast","OnAbilityPulse","OnAbilityEnd","OnAbilityRejected","OnChargeRestored"}) do locals[name]=true end
local function abilities(p,env,data)
    local defs,units,serial=data.abilities or {},{},0
    local A={}
    env.Ability=A
    local function entry(ref,name)
        return units[ref] and units[ref][name]
    end
    local function update(s)
        local name,ref,d=s.name,s.ref,s.def
        local available=s.lock
        if s.charges==0 and s.next>available then available=s.next end
        if d.command then
            -- A charge can recharge more slowly than the normal lockout.
            -- Publish the active duration per actor for the actual HUD bar.
            local duration=d.cooldown or 0
            if s.charges==0 and s.next>s.lock then duration=d.recharge or duration end
            publish(ref,p.id..":duration."..d.command,duration)
        end
        publish(ref,p.id..":charges."..name,s.charges)
        publish(ref,p.id..":cooldown."..(d.command or name),available>frame and available or nil)
        publish(ref,p.id..":casting."..name,s.active and s.active.id or nil)
    end
    local function refill(s)
        if s.timer or s.charges>=(s.def.charges or 1) then return end
        local interval=s.def.recharge or s.def.cooldown or 0
        if interval==0 then s.charges=1 return end
        s.next=frame+interval
        s.timer=schedule(p,interval,nil,function()
            s.next,s.timer=0,nil
            -- The bounded stale-object sweep may be several frames away.
            -- A missing actor must not trigger a gameplay recharge hook.
            if not env.Entity.alive(s.ref) then
                p.forget_abilities(s.ref)
                return
            end
            s.charges=s.charges+1
            refill(s)
            update(s)
            notify(p,"OnChargeRestored",{subject=s.ref,name=s.name,frame=frame,charges=s.charges})
        end)
    end
    local function event(c,why,targets)
        return {subject=c.actor,target=c.target or 0,cell=c.cell,owner=c.owner,name=c.name,
            id=c.id,frame=frame,reason=why,pulse=c.pulse,targets=targets}
    end
    local function finish(s,c,why)
        if s.active~=c then return false end
        s.active=nil
        if c.timer then cancel(p,c.timer) end
        if why~="complete" and c.visual then env.Timeline.stop(c.visual) end
        update(s)
        if s.def.endCue and env.Entity.alive(c.actor) then p.cue(s.def.endCue,c.actor,c.target,c.cell,c.owner) end
        notify(p,"OnAbilityEnd",event(c,why))
        return true
    end
    local function pulse(s,c,selected)
        if s.active~=c then return end
        local d=s.def
        if not env.Entity.alive(c.actor) or vera.get(c.actor,"Owner")~=c.owner then
            return finish(s,c,"owner")
        end
        if not env.Tags.matches(c.actor,d.required,d.blocked) then return finish(s,c,"tags") end
        if d.mode=="channel" and frame>=c.untilFrame then return finish(s,c,"complete") end
        if not selected then
            local cell
            selected,cell=p.targets(c.actor,d,c.target)
            if not selected then return finish(s,c,cell) end
            c.cell=cell
        end
        c.pulse=c.pulse+1
        -- Snapshot every visual link before applying damage. Even a
        -- lethal first hit should not erase the source of the second arc.
        if d.linkCue then
            local from=c.actor
            for _,ref in ipairs(selected) do
                if from~=ref then p.cue(d.linkCue,from,ref,vera.get(ref,"Cell"),c.owner) end
                if d.shape=="chain" then from=ref end
            end
        end
        local factor=10000
        for _,ref in ipairs(selected) do
            if not env.Entity.alive(c.actor) then break end
            for _,name in ipairs(d.effects) do
                if not env.Entity.alive(ref) then break end
                local _,why=p.apply_effect(name,c.actor,ref,factor)
                if why and why~="active" then mark(p,"effect."..name.."."..why,ref) end
            end
            factor=factor*(d.falloff or 10000)//10000
        end
        notify(p,"OnAbilityPulse",event(c,nil,selected))
        if d.mode~="channel" then return finish(s,c,"complete") end
        local untilEnd=c.untilFrame-frame
        -- Recheck ownership/life on the closing edge as well. The exclusive
        -- time check above guarantees no extra pulse on the last frame.
        local delay=untilEnd<=d.period and untilEnd or d.period
        c.timer=schedule(p,delay,nil,function() batch(p,pulse,s,c) end)
    end
    local function affordable(ref,owner,cost)
        if not cost then return true end
        if cost.ammo and cost.ammo>0 and (vera.get(ref,"Ammo") or -1)<cost.ammo then return false,"ammo" end
        if cost.money and cost.money>0 and (vera.get(owner,"Money") or -1)<cost.money then return false,"money" end
        if cost.resources and not env.Resources.canPay(owner,cost.resources) then return false,"resources" end
        for name,amount in sorted_pairs(cost.attributes or {}) do
            local row=env.Attributes.inspect(ref,name)
            if row.base-row.min<amount then return false,"attribute."..name end
        end
        return true
    end
    local function pay(ref,owner,cost)
        if not cost then return true end
        if cost.ammo and cost.ammo>0 then
            local _,rc=vera.action("AddAmmo",ref,{value=-cost.ammo})
            if rc~=0 then return false end
        end
        if cost.money and cost.money>0 then
            local _,rc=vera.action("AddMoney",owner,{value=-cost.money})
            if rc~=0 then
                if cost.ammo and cost.ammo>0 then vera.action("AddAmmo",ref,{value=cost.ammo}) end
                return false
            end
        end
        if cost.resources then assert(env.Resources.pay(owner,cost.resources),"resource ledger changed") end
        for name,amount in sorted_pairs(cost.attributes or {}) do env.Attributes.add(ref,name,-amount) end
        return true
    end
    local function check(ref,name,target,passive)
        local s=entry(ref,name)
        if not s then return nil,"not_granted" end
        if not env.Entity.alive(ref) then return nil,"actor" end
        local d=s.def
        if d.mode=="passive" and not passive then return nil,"passive" end
        if s.active then return nil,"busy" end
        if s.lock>frame then return nil,"cooldown" end
        if s.charges<=0 then return nil,"charges" end
        if not env.Tags.matches(ref,d.required,d.blocked) then return nil,"tags" end
        local owner=vera.get(ref,"Owner")
        if not owner or eliminated[owner] then return nil,"owner" end
        local ok,why=affordable(ref,owner,d.cost)
        if not ok then return nil,why end
        local targets,at=p.targets(ref,d,target)
        if not targets then return nil,at end
        return s,owner,targets,at
    end
    local function begin(ref,name,target,passive)
        local s,owner,targets,at=check(ref,name,target,passive)
        if not s then
            if not passive then notify(p,"OnAbilityRejected",{subject=ref,name=name,reason=owner,frame=frame}) end
            return false,owner
        end
        local d=s.def
        if not pay(ref,owner,d.cost) then return false,"payment" end
        serial=serial+1
        local windup=d.castTime or 0
        local c={id=serial,name=name,owner=owner,actor=ref,target=target,cell=at,pulse=0,
            untilFrame=frame+windup+(d.duration or 0)}
        s.active=c
        s.lock=frame+(d.cooldown or 0)
        s.charges=s.charges-1
        refill(s)
        update(s)
        mark(p,"cast."..name,ref)
        notify(p,"OnAbilityCast",event(c,nil,targets))
        if d.cue then c.visual=p.cue(d.cue,ref,d.target=="unit" and target or ref,at,owner) end
        if windup>0 then
            c.timer=schedule(p,windup,nil,function() batch(p,pulse,s,c) end)
        else pulse(s,c,targets) end
        return true,c.id
    end
    function A.canCast(ref,name,target)
        local state,reason=check(ref,name,target,false)
        if not state then return false,reason end
        return true
    end
    function A.cast(ref,name,target)
        assert(not in_decision,"use a timer to cast outside a decision")
        return batch(p,begin,ref,name,target,false)
    end
    function A.cancel(ref,name)
        local s=entry(ref,name)
        if not s or not s.active then return false end
        return batch(p,finish,s,s.active,"cancelled")
    end
    function A.state(ref,name)
        local s=entry(ref,name)
        if not s or not env.Entity.alive(ref) then return nil end
        return {charges=s.charges,capacity=s.def.charges or 1,remaining=clamp(s.lock-frame,0,1000000),
            recharge=clamp(s.next-frame,0,1000000),casting=s.active and s.active.id or nil}
    end
    local function revoke(ref,name,reason)
        local s=entry(ref,name)
        if not s then return false end
        if s.active then finish(s,s.active,reason) end
        if s.timer then cancel(p,s.timer) end
        if s.listener then env.Events.off(s.listener) end
        local bag=units[ref]
        bag[name]=nil
        if not next(bag) then units[ref]=nil p.untrack_abilities(ref) end
        if s.def.command then publish(ref,p.id..":duration."..s.def.command,nil) end
        publish(ref,p.id..":charges."..name,nil)
        publish(ref,p.id..":cooldown."..(s.def.command or name),nil)
        publish(ref,p.id..":casting."..name,nil)
        return true
    end
    function A.revoke(ref,name) return batch(p,revoke,ref,name,"revoked") end
    function A.grant(ref,name)
        local d=assert(defs[name],"unknown ability")
        if not env.Entity.alive(ref) or entry(ref,name) then return false end
        local s={name=name,def=d,ref=ref,charges=d.charges or 1,next=0,lock=0}
        if d.mode=="passive" then
            s.listener=env.Events.on(d.event,function()
                if s.lastTrigger==frame then return end
                s.lastTrigger=frame
                batch(p,begin,ref,name,ref,true)
            end,{target=ref})
        end
        if not units[ref] then p.track_abilities(ref) units[ref]={} end
        units[ref][name]=s
        update(s)
        return true
    end
    p.forget_abilities=function(ref)
        local bag=units[ref]
        if bag then
            for _,name in ipairs(ordered(bag)) do batch(p,revoke,ref,name,"dead") end
        end
    end
    for name,d in sorted_pairs(defs) do
        if d.command then
            env.Commands.register(d.command,{actor=true,target=d.target=="unit" and "unit" or d.target=="cell" and "cell" or "none",
                range=d.range,relation=d.relation or "enemy"},function(e)
                return A.cast(e.actor,name,e.target)
            end)
            publish(-1,p.id..":duration."..d.command,d.cooldown or d.recharge or 0)
        end
    end
end
extensions[#extensions+1]={install=abilities}

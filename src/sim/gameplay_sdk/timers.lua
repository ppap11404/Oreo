-- Indexed min-heap. Detached timers hold no closures, cancelled timers are
-- removed immediately. Ties use creation order, including across plugins.
local serial=0
-- Each plugin owns independent public and SDK pools. A full script queue
-- cannot evict another plugin, take a cooldown slot or cancel SDK handles.
-- At most 4096 reservations in each pool across the simulation.
local timer_limit=4096//sdk_plugin_slots
if timer_limit>2048 then timer_limit=2048 end
local function sooner(a,b)
    return a.due<b.due or a.due==b.due and a.id<b.id
end
local function place(heap,i,t)
    heap[i]=t
    t.i=i
end
local function sink(heap,i,t)
    while i*2<=#heap do
        local child=i*2
        if child<#heap and sooner(heap[child+1],heap[child]) then child=child+1 end
        if not sooner(heap[child],t) then break end
        place(heap,i,heap[child])
        i=child
    end
    place(heap,i,t)
end
local function fix(heap,i,t)
    while i>1 and sooner(t,heap[i//2]) do
        place(heap,i,heap[i//2])
        i=i//2
    end
    sink(heap,i,t)
end
local function detach(t)
    local heap=t.p.timerHeap
    local i=t.i
    t.i=nil
    local tail=table.remove(heap)
    if t~=tail then fix(heap,i,tail) end
end
local function schedule(p,delay,interval,fn,public)
    assert(integer(delay,1,0x7fffffff) and type(fn)=="function","invalid frame timer")
    if public then
        if p.userTimers>=timer_limit then
            p.refusedTimers=p.refusedTimers+1
            return nil,"quota"
        end
        p.userTimers=p.userTimers+1
    else
        assert(p.ruleTimers<timer_limit,"plugin SDK timer quota")
        p.ruleTimers=p.ruleTimers+1
    end
    local n=p.userTimers+p.ruleTimers
    if n>p.peakTimers then p.peakTimers=n end
    serial=serial+1
    local t={p=p,id=serial,due=frame+delay,interval=interval,fn=fn,public=public}
    p.timers[t.id]=t
    local heap=p.timerHeap
    fix(heap,#heap+1,t)
    return t.id
end
local function cancel(p,id)
    local t=p.timers[id]
    if not t then return false end
    p.timers[id]=nil
    if t.public then p.userTimers=p.userTimers-1 else p.ruleTimers=p.ruleTimers-1 end
    if t.i then detach(t) end
    return true
end
extensions[#extensions+1]={
    install=function(p,env)
        p.timers,p.timerHeap={},{}
        p.userTimers,p.ruleTimers,p.peakTimers,p.refusedTimers=0,0,0,0
        p.drop_timers=function()
            -- A quota fault can interrupt a sift in progress. Discard only
            -- this owner's heap, without traversing any partial nodes.
            p.timers,p.timerHeap={},{}
            p.userTimers,p.ruleTimers=0,0
        end
        env.Timer={
            after=function(delay,fn) return schedule(p,delay,nil,fn,true) end,
            every=function(n,fn) return schedule(p,n,n,fn,true) end,
            cancel=function(id)
                local t=p.timers[id]
                if not t or not t.public then return false end
                return cancel(p,id)
            end,
            remaining=function(id)
                local t=p.timers[id]
                if t and t.public then return t.due-frame end
            end,
            stats=function()
                return {user=p.userTimers,internal=p.ruleTimers,limit=timer_limit,
                    available=timer_limit-p.userTimers,peak=p.peakTimers,rejected=p.refusedTimers}
            end
        }
    end,
    tick=function(tick)
        -- Read one head per plugin. A callback may cancel pending work
        -- through a dependency, so re-evaluate the heads after dispatch.
        -- The serial breaks ties globally, independent of plugin order.
        while not ending do
            local t
            for _,p in ipairs(plugins) do
                local head=p.timerHeap[1]
                if head and not p.disabled and head.due<=tick and (not t or sooner(head,t)) then t=head end
            end
            if not t then break end
            detach(t)
            -- Free a one-shot before its callback so it can schedule a
            -- successor at capacity. A periodic task retains exactly one
            -- reservation until it stops or explicitly cancels itself.
            if not t.interval then cancel(t.p,t.id) end
            local again=call(t.p,t.fn,t.id,tick)
            if t.p.disabled then t.p.drop_timers() end
            if not t.p.disabled and t.interval and again~=false and t.p.timers[t.id] then
                t.due=tick+t.interval
                local heap=t.p.timerHeap
                fix(heap,#heap+1,t)
            elseif t.interval then
                cancel(t.p,t.id)
            end
        end
    end
}

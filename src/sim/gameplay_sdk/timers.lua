-- Three bounded queues per plugin. Script handles cannot cancel cooldowns.
-- Cosmetic timelines cannot consume gameplay or script reservations.
local serial,timeline_limit=0,128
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
    local heap,i=t.heap,t.i
    t.i=nil
    local tail=table.remove(heap)
    if t~=tail then fix(heap,i,tail) end
end
local function schedule(p,delay,interval,fn,heap)
    assert(integer(delay,1,0x7fffffff) and type(fn)=="function","invalid frame timer")
    heap=heap or p.ruleHeap
    if heap==p.timerHeap then
        if p.userTimers>=timer_limit then
            p.refusedTimers=p.refusedTimers+1
            return nil,"quota"
        end
        p.userTimers=p.userTimers+1
    elseif heap==p.ruleHeap then
        assert(p.ruleTimers<timer_limit,"plugin SDK timer quota")
        p.ruleTimers=p.ruleTimers+1
    else
        -- A playing timeline owns at most one scheduled key.
        assert(heap==p.cueHeap and #heap<timeline_limit,"timeline timer quota")
    end
    local t={p=p,heap=heap,id=serial+1,due=frame+delay,interval=interval,fn=fn}
    serial=t.id
    p.timers[t.id]=t
    fix(heap,#heap+1,t)
    local n=p.userTimers+p.ruleTimers+#p.cueHeap
    if n>p.peakTimers then p.peakTimers=n end
    return t.id
end
local function cancel(p,id)
    local t=p.timers[id]
    if not t then return false end
    p.timers[id]=nil
    if t.heap==p.timerHeap then p.userTimers=p.userTimers-1
    elseif t.heap==p.ruleHeap then p.ruleTimers=p.ruleTimers-1 end
    if t.i then detach(t) end
    return true
end
local function fire(t,tick)
    local p=t.p
    detach(t)
    -- Free one-shots before callbacks; keep a periodic reservation until
    -- cancelled, including while the callback itself is running.
    if not t.interval then cancel(p,t.id) end
    local lag=tick-t.due
    if lag>0 then
        p.lateTimers=p.lateTimers+1
        if lag>p.timerPeakLag then p.timerPeakLag=lag end
    end
    local again=call(p,t.fn,t.id,tick)
    if p.disabled then p.drop_timers()
    elseif t.interval and again~=false and p.timers[t.id] then
        t.due=tick+t.interval
        fix(t.heap,#t.heap+1,t)
    elseif t.interval then cancel(p,t.id) end
end

-- Merge only the nonempty due queues. Heads are snapshots, since one
-- callback may cancel another queue's next timer via a dependency. Newly
-- scheduled work is always strictly in the future. Each replacement head
-- therefore only moves down, and no callback mutates this temporary heap.
local function run_due(tick,floor,protected)
    local ready={}
    local function offer(heap,allowance)
        local t=heap[1]
        if t and t.due<=tick then
            fix(ready,#ready+1,{heap=heap,due=t.due,id=t.id,left=allowance})
        end
    end
    for _,p in ipairs(plugins) do
        if not p.disabled then
            offer(p.ruleHeap)
            if protected then
                if p.userTick~=tick then offer(p.timerHeap,1) end
            else
                offer(p.timerHeap)
                offer(p.cueHeap)
            end
        end
    end
    while ready[1] and not ending and remaining()>floor do
        local q=ready[1]
        local t=q.heap[1]
        if t and t.id==q.id and not t.p.disabled then
            if t.heap==t.p.timerHeap then t.p.userTick=tick end
            fire(t,tick)
            if q.left then q.left=q.left-1 end
        end
        local nextJob=q.heap[1]
        if q.left~=0 and nextJob and nextJob.due<=tick and not nextJob.p.disabled then
            q.due,q.id=nextJob.due,nextJob.id
            sink(ready,1,q)
        else
            local last=table.remove(ready)
            if last~=q then sink(ready,1,last) end
        end
    end
    return ready[1]~=nil
end
local function lag(heap)
    local t=heap[1]
    return t and t.due<frame and frame-t.due or 0
end
extensions[#extensions+1]={
    install=function(p,env)
        p.peakTimers,p.refusedTimers,p.lateTimers,p.timerPeakLag=0,0,0,0
        p.drop_timers=function()
            -- A quota fault can interrupt a sift. Drop this owner's roots
            -- without traversing any partial nodes.
            p.timers,p.timerHeap,p.ruleHeap,p.cueHeap={},{},{},{}
            p.userTimers,p.ruleTimers=0,0
        end
        p.drop_timers()
        env.Timer={
            after=function(delay,fn) return schedule(p,delay,nil,fn,p.timerHeap) end,
            every=function(n,fn) return schedule(p,n,n,fn,p.timerHeap) end,
            cancel=function(id)
                local t=p.timers[id]
                if not t or t.heap~=p.timerHeap then return false end
                return cancel(p,id)
            end,
            remaining=function(id)
                local t=p.timers[id]
                if t and t.heap==p.timerHeap then return t.due>frame and t.due-frame or 0 end
            end,
            stats=function()
                local wait=lag(p.timerHeap)
                local rule,cue=lag(p.ruleHeap),lag(p.cueHeap)
                if rule>wait then wait=rule end
                if cue>wait then wait=cue end
                return {user=p.userTimers,internal=p.ruleTimers,timelines=#p.cueHeap,limit=timer_limit,
                    available=timer_limit-p.userTimers,peak=p.peakTimers,rejected=p.refusedTimers,
                    lag=wait,late=p.lateTimers,peakLag=p.timerPeakLag}
            end
        }
    end,
    tick=function(tick)
        -- Deterministic fuel, never elapsed host time. Preserve normal
        -- creation order until pressure is real. Give rules and owners
        -- not yet served a last slice, then yield for AI and on_frame.
        local left=remaining()
        if run_due(tick,left*2//3,false) and not ending and remaining()>left//2 then
            run_due(tick,left//2,true)
        end
    end
}

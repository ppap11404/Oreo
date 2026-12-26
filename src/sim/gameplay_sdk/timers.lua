-- Indexed min-heap. Detached timers hold no closures, cancelled timers are
-- removed immediately. Ties use creation order, including across plugins.
local heap, serial = {}, 0
local timer_limit=2048
local function sooner(a,b)
    return a.due<b.due or a.due==b.due and a.id<b.id
end
local function place(i,t)
    heap[i]=t
    t.i=i
end
local function sink(i,t)
    while i*2<=#heap do
        local child=i*2
        if child<#heap and sooner(heap[child+1],heap[child]) then child=child+1 end
        if not sooner(heap[child],t) then break end
        place(i,heap[child])
        i=child
    end
    place(i,t)
end
local function fix(i,t)
    while i>1 and sooner(t,heap[i//2]) do
        place(i,heap[i//2])
        i=i//2
    end
    sink(i,t)
end
local function detach(t)
    local i=t.i
    t.i=nil
    local tail=table.remove(heap)
    if t~=tail then fix(i,tail) end
end
local function schedule(p,delay,interval,fn)
    assert(integer(delay,1,0x7fffffff) and type(fn)=="function","invalid frame timer")
    assert(#heap<timer_limit,"timer quota")
    serial=serial+1
    local t={p=p,id=serial,due=frame+delay,interval=interval,fn=fn}
    p.timers[t.id]=t
    fix(#heap+1,t)
    return t.id
end
local function cancel(p,id)
    local t=p.timers[id]
    if not t then return false end
    p.timers[id]=nil
    if t.i then detach(t) end
    return true
end
extensions[#extensions+1]={
    install=function(p,env)
        p.timers={}
        p.drop_timers=function()
            if not next(p.timers) then return end
            -- Linear, in-place heap rebuild. A burst of thousands of timers
            -- should not require a sort and a separate reheap for each one.
            local n=0
            for i=1,#heap do
                local item=heap[i]
                if item.p~=p then n=n+1 place(n,item) end
            end
            for i=#heap,n+1,-1 do heap[i]=nil end
            for i=n//2,1,-1 do sink(i,heap[i]) end
            p.timers={}
        end
        env.Timer={
            after=function(delay,fn) return schedule(p,delay,nil,fn) end,
            every=function(n,fn) return schedule(p,n,n,fn) end,
            cancel=function(id) return cancel(p,id) end,
            remaining=function(id)
                local t=p.timers[id]
                return t and t.due-frame
            end
        }
    end,
    tick=function(tick)
        while not ending and heap[1] and heap[1].due<=tick do
            local t=heap[1]
            detach(t)
            local again=call(t.p,t.fn,t.id,tick)
            if t.p.disabled then t.p.drop_timers() end
            if not t.p.disabled and t.interval and again~=false and t.p.timers[t.id] then
                t.due=tick+t.interval
                fix(#heap+1,t)
            else
                t.p.timers[t.id]=nil
            end
        end
    end
}

-- Indexed min-heap. Detached timers hold no closures, cancelled timers are
-- removed immediately. Ties use creation order, including across plugins.
local heap, serial = {}, 0
local function sooner(a,b)
    return a.due<b.due or a.due==b.due and a.id<b.id
end
local function place(i,t)
    heap[i]=t
    t.i=i
end
local function fix(i,t)
    while i>1 and sooner(t,heap[i//2]) do
        place(i,heap[i//2])
        i=i//2
    end
    while i*2<=#heap do
        local child=i*2
        if child<#heap and sooner(heap[child+1],heap[child]) then child=child+1 end
        if not sooner(heap[child],t) then break end
        place(i,heap[child])
        i=child
    end
    place(i,t)
end
local function detach(t)
    local i=t.i
    t.i=nil
    local tail=table.remove(heap)
    if t~=tail then fix(i,tail) end
end
local function schedule(p,delay,interval,fn)
    assert(integer(delay,1,0x7fffffff) and type(fn)=="function","invalid frame timer")
    assert(#heap<2048,"timer quota")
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
            for _,id in ipairs(ordered(p.timers)) do cancel(p,id) end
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
            if not t.p.disabled and t.interval and again~=false and t.p.timers[t.id] then
                t.due=tick+t.interval
                fix(#heap+1,t)
            else
                t.p.timers[t.id]=nil
            end
        end
    end
}

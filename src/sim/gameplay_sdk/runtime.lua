-- Compiled into the mod's deterministic simulation source. Framework locals
-- never enter the environment of a user-authored chunk.
local chunk, remaining = _sdk_chunk, _sdk_remaining
_sdk_chunk, _sdk_remaining = nil, nil
local plugins, by_id, extensions = {}, {}, {}
local frame, started, ending = 0, false, false
local current, depth = nil, 0

local function integer(n, low, high)
    return type(n)=="number" and n>=low and n<=high and n%1==0
end
local function key(s)
    return type(s)=="string" and #s<=48 and s:match("^[A-Za-z][A-Za-z0-9_.%-]*$")~=nil
end
local function shallow(t)
    local copy={}
    for k,v in next,t do copy[k]=v end
    return copy
end
local function ordered(t)
    local keys={}
    for k in next,t do
        assert(type(k)=="string" or type(k)=="number","expected string or numeric key")
        keys[#keys+1]=k
    end
    table.sort(keys,function(a,b)
        if type(a)~=type(b) then return type(a)=="number" end
        return a<b
    end)
    return keys
end
local function sorted_pairs(t)
    local keys,i=ordered(t),0
    return function()
        i=i+1
        local k=keys[i]
        if k~=nil then return k,t[k] end
    end
end
-- Copy only plain data across boundaries. No shared tables, closures,
-- metatables or references to another plugin's private environment.
local function copy(value)
    local left=4096
    local function visit(v,level)
        left=left-1
        assert(left>=0 and level<=16,"plugin value too large or cyclic")
        if type(v)=="table" then
            assert(not getmetatable(v),"metatables may not cross a plugin boundary")
            local result={}
            for k,x in next,v do
                assert(type(k)=="string" or type(k)=="number","invalid plugin key")
                result[k]=visit(x,level+1)
            end
            return result
        end
        assert(v==nil or type(v)=="string" or type(v)=="boolean" or type(v)=="number","invalid plugin value")
        return v
    end
    return visit(value,0)
end

-- The C guard preempts even a loop that never returns to Lua. Bootstrap
-- and host failures still fail the match. At runtime, retire the offending
-- plugin and its declared consumers. A custom victory rule is mandatory.
local guard,records,fail,retire = _sdk_guard,_sdk_records,_sdk_fail
local bootstrap=_sdk_bootstrap
_sdk_guard,_sdk_records,_sdk_fail,_sdk_bootstrap=nil,nil,nil,nil
local running,nested=false,{}
local function disable(p,reason)
    if p.disabled then return end
    p.disabled,p.batch=reason,nil
    if p.data.mode or p.critical then fail(p.id,reason) end
    retire(p,reason)
    for _,consumer in ipairs(plugins) do
        if consumer.requires[p.id] then disable(consumer,3) end
    end
end
local function call(p,fn,...)
    if fn==nil or p.disabled then return end
    local parent,prior=current,depth
    if prior>=16 or type(fn)~="function" then
        if not running then error("invalid gameplay call or excessive nesting") end
        disable(p,1)
        return
    end
    current,depth=p,prior+1
    nested[depth]=0
    local before=remaining()
    local code,result
    if running then
        local budget=p.budget
        if not started then
            budget=budget*8
        else
            -- Per-frame, not per invocation: a burst of small timers or
            -- notifications must not bypass the declared operation limit.
            if p.meterFrame~=frame then p.meterFrame,p.spent=frame,0 end
            budget=budget-p.spent
        end
        -- Leave other plugins a share even if one declares the VM maximum.
        if #plugins>1 and budget>before*2//3 then budget=before*2//3 end
        code,result=guard(p.index,budget,p.owned,fn,...)
    else
        result=bootstrap(p.owned,fn,...)
    end
    local used=before-remaining()
    current,depth=parent,prior
    p.calls=p.calls+1
    -- An inner callback's work is already in its caller's elapsed count.
    -- Attribute it to the inner plugin only, including exported functions.
    local exclusive=used-nested[prior+1]
    if parent then nested[prior]=nested[prior]+used end
    p.used=p.used+exclusive
    if running and started then p.spent=p.spent+exclusive end
    if used>p.peak then p.peak=used end
    if code and code~=0 then disable(p,code) end
    if running and parent and parent.disabled then error("dependent plugin suspended") end
    if not p.disabled then return result end
end
-- Validate the complete filter in the same guard as the owning plugin.
-- A delayed sample must not borrow a mutable table from its author.
local function sample_area(q) return {vera.find(q)} end
local function watch(p,options,fn,interval,frames)
    if not integer(interval or 1,1,0x7fffffff) or
        not integer(frames or 1,1,0x7fffffff) then return nil,3 end
    local function query(q,tick)
        frame=tick
        local result=call(p,sample_area,q)
        if not result then return {},0,3 end
        return result[1],result[2],result[3]
    end
    return vera.watch_area(copy(options),fn,interval,frames,query,p.owned)
end
-- Matches the resource kind written by native invoke for both Modify
-- imports. Attribute rows take their handles out of this public set.
local modifier_handle=8
local function api(p)
    local v=shallow(vera)
    -- Low-level subscriptions must pass through the same callback boundary.
    -- A handle belonging to a different plugin is never released here.
    p.raw,p.owned={},{}
    local function guarded(fn)
        assert(type(fn)=="function","callback expected")
        return function(e)
            if p.disabled then return end
            frame=e.frame
            return call(p,fn,e)
        end
    end
    local function retain(h,rc)
        if h then
            p.raw[h]=true
            p.owned[h]=nil
        end
        return h,rc
    end
    v.on=function(name,fn,opt) return retain(vera.on(name,guarded(fn),opt)) end
    v.watch_area=function(options,fn,interval,frames)
        return retain(watch(p,options,guarded(fn),interval,frames))
    end
    v.off=function(h)
        if not p.raw[h] then return 1 end
        local rc=vera.off(h)
        if rc==0 or rc==1 then p.raw[h]=nil end
        return rc
    end
    v.unmodify=function(h)
        if p.owned[h]~=modifier_handle then return 1 end
        local rc=vera.unmodify(h)
        if rc==0 or rc==1 then p.owned[h]=nil end
        return rc
    end
    v.log=function(s) vera.log("["..p.id.."] "..tostring(s)) end
    local plugin={id=p.id,api="1.0",version=p.version,settings=copy(p.settings)}
    function plugin.data(name)
        assert(key(name),"expected data key")
        return copy(p.data[name])
    end
    function plugin.trace(name,ref)
        assert(key(name) and (ref==nil or type(ref)=="number"),"invalid trace")
        -- Resolve the trace writer captured by the trusted framework.
        p.mark(name,ref)
    end
    function plugin.provide(name,fn)
        assert(not started and key(name) and type(fn)=="function" and not p.exports[name],"bad or duplicate export")
        p.exports[name]=fn
    end
    function plugin.require(id)
        assert(p.requires[id],"missing declared dependency "..tostring(id))
        local dep=by_id[id]
        local proxy={}
        for _,name in ipairs(ordered(dep.exports)) do
            proxy[name]=function(value)
                return copy(call(dep,dep.exports[name],copy(value)))
            end
        end
        return proxy
    end
    function plugin.log(s) v.log(s) end
    local env={
        vera=v,Plugin=plugin,assert=assert,error=error,ipairs=ipairs,pairs=sorted_pairs,
        tonumber=tonumber,tostring=tostring,type=type,select=select,
        table=shallow(table),string=shallow(string),utf8=shallow(utf8),
        setmetatable=setmetatable,rawequal=rawequal,rawlen=rawlen,rawget=rawget,rawset=rawset,
        _VERSION=_VERSION
    }
    env._G=env
    if p.id=="oreo.legacy" then
        env.getmetatable=getmetatable
        env.next=next
    end
    return env
end

local function register(spec,source)
    local p=spec
    p.used,p.calls,p.peak,p.exports,p.requires=0,0,0,{},{}
    p.high,p.total,p.samples=0,0,0
    p.index=#plugins+1
    plugins[p.index]=p
    by_id[p.id]=p
    for _,id in ipairs(p.dependencies) do
        assert(by_id[id],"dependency order mismatch")
        p.requires[id]=true
    end
    p.env=api(p)
    for _,extension in ipairs(extensions) do
        if extension.install then extension.install(p,p.env,p.data) end
    end
    call(p,chunk(source,"@"..p.id.."/simulation.lua",p.env))
    call(p,p.env.on_load)
end
local function ready()
    for _,extension in ipairs(extensions) do
        if extension.ready then extension.ready() end
    end
end
function on_start(tick)
    frame=tick
    running=true
    for _,extension in ipairs(extensions) do
        if extension.start then extension.start() end
    end
    for _,p in ipairs(plugins) do call(p,p.env.on_start,tick) end
    started=true
end
function on_frame(tick)
    if ending then return end
    frame=tick
    for _,extension in ipairs(extensions) do
        if extension.tick then extension.tick(tick) end
        if ending then return end
    end
    for _,p in ipairs(plugins) do
        call(p,p.env.on_frame,tick)
        if ending then return end
    end
    for _,extension in ipairs(extensions) do
        if extension.finish then extension.finish(tick) end
    end
end
local function stop(winner)
    if ending then return end
    ending=true
    for i=#plugins,1,-1 do
        local p=plugins[i]
        call(p,p.env.on_stop,winner)
    end
end

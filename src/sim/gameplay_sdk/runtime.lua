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
local function call(p,fn,...)
    if fn==nil then return end
    depth=depth+1
    assert(depth<=16,"plugin call nesting limit")
    local parent=current
    current=p
    local before=remaining()
    local result=fn(...)
    local used=before-remaining()
    p.calls=p.calls+1
    p.used=p.used+used
    if used>p.peak then p.peak=used end
    if started and used>p.budget then
        error(p.id.." exceeded callback budget "..p.budget)
    end
    current=parent
    depth=depth-1
    return result
end
local function api(p)
    local v=shallow(vera)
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

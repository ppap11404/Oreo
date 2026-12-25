-- Runs in a *different* Lua interpreter from the match. A command is
-- encoded by the client only in response to a real local input event.
local nodes,by_id,actions={}, {}, {}
local json
local function quote(s)
    return '"'..s:gsub('[%z\1-\31\\"]',function(c)
        if c=='\\' or c=='"' then return '\\'..c end
        return string.format("\\u%04x",string.byte(c))
    end)..'"'
end
json=function(v,level)
    level=level or 0
    assert(level<=12,"UI values too deep or cyclic")
    if type(v)=="string" then return quote(v) end
    if type(v)=="number" or type(v)=="boolean" then return tostring(v) end
    assert(type(v)=="table","invalid UI field")
    local parts={}
    if v[1]~=nil then
        for i,item in ipairs(v) do parts[i]=json(item,level+1) end
        return "["..table.concat(parts,",").."]"
    end
    local keys={}
    for k in pairs(v) do
        assert(type(k)=="string","invalid UI key")
        keys[#keys+1]=k
    end
    table.sort(keys)
    for _,k in ipairs(keys) do
        local value=v[k]
        -- Lua cannot distinguish an empty list from an empty object.
        local empty=k=="items" and type(value)=="table" and next(value)==nil
        parts[#parts+1]=quote(k)..":"..(empty and "[]" or json(value,level+1))
    end
    return "{"..table.concat(parts,",").."}"
end
UI={}
function UI.create(def)
    assert(type(def)=="table" and type(def.id)=="string" and not by_id[def.id],"duplicate or missing UI id")
    assert(#nodes<128,"UI widget quota")
    nodes[#nodes+1]=def
    by_id[def.id]=def
    if def.click then
        UI.on(def.id,def.click)
        def.click=nil
    end
    return def.id
end
function UI.on(id,fn)
    assert(by_id[id] and type(fn)=="function","unknown widget or invalid click handler")
    actions[id]=fn
    by_id[id].callback=true
end
function UI.set(id,field,value)
    assert(field~="id" and field~="callback","immutable field")
    assert(by_id[id],"unknown widget")[field]=value
end
function UI.bind(id,binding)
    UI.set(id,"bind",binding)
end
local function snapshot(command)
    return '{"nodes":'..(#nodes>0 and json(nodes) or "[]")..
        (command and ',"intent":'..json(command) or "")..'}'
end
function UI.send(command,arg)
    return {command=command,arg=arg or 0}
end
function _ui_event(id,index,value,selection,house,tick)
    if id=="@swap" then
        local items=assert(nodes[index].items)
        local from,to=value,selection
        assert(items[from] and items[to],"list changed during drag")
        items[from],items[to]=items[to],items[from]
        return snapshot()
    end
    local fn=assert(actions[id],"unknown UI callback")
    return snapshot(fn{widget=id,index=index,value=value,selection=selection,house=house,frame=tick})
end

-- Real object handles are never truncated to a slot. Custom columns (and
-- aggregate tag counts) live on the native VM. Authoritative engine fields
-- are projected on demand, never mirrored into a second simulation.
locals.OnComponentChanged,locals.OnTagChanged,locals.OnArchetype = true,true,true
local projections = {
    Health={"Health","Strength"}, Transform={"Cell","Facing"},
    Controller={"Owner","Type"}, Movement={"Mission","Cell"},
    Targeting={"Mission","Target"}, Armor={"Armor"}, Veterancy={"Experience"}
}
local function entity_sdk(p,env,data)
    local E,T={},{}
    env.Entity,env.Tags=E,T
    local defs,tagIds,tagSources,serial={},{},{},0
    local function request(op,ref,col,arg,input)
        local words,rc=records(op,p.index,ref or 0,col or 0,arg or 0,input)
        if not words then error(rc==3 and "component store full" or "invalid component request") end
        return words
    end
    p.records=request
    local function object(ref)
        assert(integer(ref,1,(1<<46)-1),"expected an object reference")
        return ref
    end
    local function next_id()
        assert(serial<1024,"component and tag type quota")
        serial=serial+1
        return serial
    end
    local function of(name)
        return assert(defs[name],"unknown component "..tostring(name))
    end
    local function tag_id(name)
        assert(key(name),"bad tag name")
        if not tagIds[name] then tagIds[name]=next_id() end
        return tagIds[name]
    end
    function E.define(name,fields)
        assert(not started and key(name) and not defs[name] and not projections[name],"invalid component type")
        local keys=ordered(fields)
        assert(#keys>=1 and #keys<=16,"expected 1..16 fields")
        local d={id=next_id(),keys=keys,fields={},offset={}}
        for i,k in ipairs(keys) do
            assert(key(k),"bad component field")
            local f=fields[k]
            if type(f)=="number" then f={initial=f} end
            local lo,hi,v=number(f.min or -1000000000),number(f.max or 1000000000),number(f.initial or 0)
            assert(lo<=v and v<=hi,"bad component bounds")
            d.fields[k]={min=lo,max=hi,initial=v}
            d.offset[k]=i
        end
        defs[name]=d
    end
    for name,fields in sorted_pairs(data.components or {}) do E.define(name,fields) end
    for _,tag in ipairs(data.tags or {}) do tag_id(tag) end
    local function encode(d,values,prior)
        local words={}
        for k in next,values do assert(d.fields[k],"unknown component field "..tostring(k)) end
        for i,k in ipairs(d.keys) do
            local spec=d.fields[k]
            local v=values[k]
            if v==nil then v=prior and prior[i] or spec.initial end
            assert(integer(v,spec.min,spec.max),"out of bounds: "..k)
            words[i]=v|0
        end
        return words
    end
    local function decode(keys,words)
        if #words==0 then return nil end
        local row={}
        for i,k in ipairs(keys) do row[k]=words[i] end
        return row
    end
    function E.alive(ref)
        return integer(ref,1,(1<<46)-1) and not not live_unit(ref)
    end
    function E.get(ref,name)
        if not E.alive(ref) then return nil end
        if projections[name] then
            local rows,rc=vera.get_many({ref},projections[name])
            if rc~=0 then return nil end
            return decode(projections[name],rows[1])
        end
        local d=of(name)
        return decode(d.keys,request(2,ref,d.id))
    end
    function E.has(ref,name)
        if projections[name] then return E.get(ref,name)~=nil end
        return E.alive(ref) and request(4,ref,of(name).id)[1]==1
    end
    local function changed(ref,name,reason)
        notify(p,"OnComponentChanged",{subject=ref,name=name,reason=reason,frame=frame})
    end
    function E.add(ref,name,values)
        if not E.alive(ref) then return false,"dead" end
        local d=of(name)
        if request(4,ref,d.id)[1]==1 then return false,"exists" end
        request(1,ref,d.id,0,encode(d,values or {}))
        changed(ref,name,"add")
        return true
    end
    function E.set(ref,name,values)
        if not E.alive(ref) then return false,"dead" end
        local d=of(name)
        local old=request(2,ref,d.id)
        if #old==0 then return false,"missing" end
        request(1,ref,d.id,0,encode(d,values,old))
        changed(ref,name,"set")
        return true
    end
    function E.remove(ref,name)
        if request(3,object(ref),of(name).id)[1]==0 then return false end
        changed(ref,name,"remove")
        return true
    end
    local function live_rows(refs)
        if #refs==0 then return {} end
        local rows,rc=vera.get_many(refs,{"Health"})
        local alive={}
        for i,ref in ipairs(refs) do
            if rc==0 then alive[i]=rows[i][1]>0 else alive[i]=live_unit(ref) end
        end
        return alive
    end
    -- Sorted, cursor-based intersection of custom columns and #tags.
    function E.query(names,after,limit)
        local ids={}
        for i,name in ipairs(names) do
            if name:sub(1,1)=="#" then
                local id=tagIds[name:sub(2)]
                if not id then return {},0 end
                ids[i]=id
            else ids[i]=of(name).id end
        end
        local page=request(5,after,0,limit or 64,ids)
        local result={}
        local cursor=table.remove(page,1)
        local alive=live_rows(page)
        for i,id in ipairs(page) do
            if alive[i] then result[#result+1]=id end
        end
        return result,cursor
    end
    function E.column(refs,name,field)
        local d=of(name)
        local words=request(8,0,d.id,assert(d.offset[field],"unknown field"),refs)
        local result={}
        local alive=live_rows(refs)
        for i=1,#refs do
            result[i]=words[i*2-1]==1 and alive[i] and words[i*2] or false
        end
        return result
    end
    function E.setColumn(refs,name,field,values)
        local d=of(name)
        local spec=assert(d.fields[field],"unknown field")
        assert(#refs>0 and #refs<=128 and #refs==#values,"expected 1..128 matching rows")
        local words,seen={},{}
        for i,ref in ipairs(refs) do
            object(ref)
            if seen[ref] then return false,"duplicate" end
            if not integer(values[i],spec.min,spec.max) then return false,"bounds" end
            seen[ref]=true
            words[2*i-1],words[2*i]=ref,values[i]|0
        end
        local alive=live_rows(refs)
        for i=1,#refs do if not alive[i] then return false,"dead" end end
        if request(14,0,d.id,d.offset[field],words)[1]==0 then return false,"missing" end
        if p.listeners.OnComponentChanged then
            batch(p,function()
                for i=1,#words,2 do changed(words[i],name,"set") end
            end)
        end
        return true
    end
    function E.stats()
        local v=request(7)
        return {entities=v[1],rows=v[2],words=v[3]}
    end
    -- Spatial and relation filtering stay in SimHost. Batched reads use a
    -- single host crossing and preserve the original object order.
    function E.scan(options,fields)
        local refs,cursor,rc=vera.find(options)
        if rc~=0 or #refs==0 then return {},cursor,rc end
        local values,status=vera.get_many(refs,fields)
        if status~=0 then return {},cursor,status end
        local rows={}
        for i,ref in ipairs(refs) do
            rows[i]=decode(fields,values[i])
            rows[i].ref=ref
        end
        return rows,cursor,0
    end

    local function tag_change(ref,name,previous,count)
        if previous==count then return end
        if count==0 then request(3,ref,tagIds[name])
        else request(1,ref,tag_id(name),0,{count}) end
        notify(p,"OnTagChanged",{subject=ref,name=name,frame=frame,previous=previous,count=count})
    end
    function T.count(ref,name)
        if not tagIds[name] or not E.alive(ref) then return 0 end
        return request(2,ref,tagIds[name])[1] or 0
    end
    function T.has(ref,name) return T.count(ref,name)>0 end
    function T.matches(ref,required,blocked)
        for _,name in ipairs(required or {}) do if not T.has(ref,name) then return false end end
        for _,name in ipairs(blocked or {}) do if T.has(ref,name) then return false end end
        return true
    end
    function T.remove(ref,name,source)
        source=source or "base"
        local set=tagSources[ref]
        local row=set and set[name]
        if not row or not row.sources[source] then return false end
        local timer=row.sources[source]
        if timer~=true then cancel(p,timer) end
        row.sources[source]=nil
        row.count=row.count-1
        if row.count==0 then
            set[name]=nil
            if not next(set) then tagSources[ref]=nil end
        end
        tag_change(ref,name,row.count+1,row.count)
        return true
    end
    function T.add(ref,name,source,duration)
        source=source or "base"
        assert(key(source) and key(name) and (not duration or integer(duration,1,1000000)),"invalid tag grant")
        if not E.alive(ref) then return false end
        local set=tagSources[ref] or {}
        local row=set[name] or {count=0,sources={}}
        local old=row.sources[source]
        assert(old or row.count<64,"tag source limit")
        tagSources[ref],set[name]=set,row
        local prior=row.count
        if old and old~=true then cancel(p,old) end
        if not old then row.count=row.count+1 end
        row.sources[source]=duration and schedule(p,duration,nil,function()
            T.remove(ref,name,source)
        end) or true
        tag_change(ref,name,prior,row.count)
        return true
    end

    local prefabs=data.archetypes or {}
    local applied={}
    local marker,abilityMarker
    local fxMarker
    p.track_effects=function(ref,active)
        fxMarker=fxMarker or next_id()
        if active then request(1,ref,fxMarker,0,{1}) else request(3,ref,fxMarker) end
    end
    p.track_abilities=function(ref)
        abilityMarker=abilityMarker or next_id()
        request(1,ref,abilityMarker,0,{1})
    end
    p.untrack_abilities=function(ref)
        if abilityMarker then request(3,ref,abilityMarker) end
    end
    local function compose(ref,name)
        local a=assert(prefabs[name],"unknown archetype")
        if not E.alive(ref) then return false,"dead" end
        if a.type and vera.get(ref,"Type")~=vera.type_ref(a.type) then return false,"type" end
        if applied[ref] then return false,"exists" end
        if a.behavior and not p.ai_room(ref) then return false,"quota" end
        for k in sorted_pairs(a.components or {}) do if E.has(ref,k) then return false,"conflict" end end
        marker=marker or next_id()
        request(1,ref,marker,0,{1})
        applied[ref]=name
        for k,v in sorted_pairs(a.components or {}) do E.add(ref,k,v) end
        for _,tag in ipairs(a.tags or {}) do T.add(ref,tag,"archetype") end
        for attr,value in sorted_pairs(a.attributes or {}) do env.Attributes.set(ref,attr,value) end
        for _,ability in ipairs(a.abilities or {}) do env.Ability.grant(ref,ability) end
        if a.behavior then env.AI.start(ref,a.behavior) end
        notify(p,"OnArchetype",{name=name,subject=ref,frame=frame})
        return true
    end
    function E.apply(ref,name) return batch(p,compose,ref,name) end
    function E.archetype(ref) if E.alive(ref) then return applied[ref] end end
    function E.spawn(name,owner,cell,mission)
        local a=assert(prefabs[name],"unknown archetype")
        if a.behavior and not p.ai_room() then return nil,3 end
        local ref,rc=spawn_object(owner,assert(a.type,"spawn requires type"),cell,mission)
        if not ref or rc~=0 then return nil,rc end
        if applied[ref]~=name then assert(E.apply(ref,name)) end
        return ref,0
    end
    -- A fresh object ID never inherits a recycled slot's fields. Also
    -- reclaim rows for scripted removes that don't deliver Killed.
    local cursor=0
    p.collect_objects=function()
        local page=request(5,cursor,0,12)
        cursor=page[1]
        for i=2,#page do
            local ref=page[i]
            if not live_unit(ref) then
                if p.forget_effects then p.forget_effects(ref) end
                for _,row in sorted_pairs(tagSources[ref] or {}) do
                    for _,timer in sorted_pairs(row.sources) do if timer~=true then cancel(p,timer) end end
                end
                applied[ref],tagSources[ref]=nil,nil
                request(6,ref)
                if p.forget_abilities then p.forget_abilities(ref) end
                env.Attributes.clear(ref)
                env.AI.stop(ref)
            end
        end
    end
    p.start_prefabs=function()
        for name,a in sorted_pairs(prefabs) do
            if a.auto then
                local function load(after)
                    local refs,cursor,rc=vera.find{type=a.type,after=after,limit=12}
                    assert(rc==0,"unknown archetype type "..a.type)
                    for _,ref in ipairs(refs) do E.apply(ref,name) end
                    if cursor~=0 then schedule(p,1,nil,function() load(cursor) end) end
                end
                env.Events.on("OnBirth",function(e) E.apply(e.subject,name) end,{type=a.type})
                load(0)
            end
        end
    end
end
extensions[#extensions+1]={
    install=entity_sdk,
    start=function()
        for _,p in ipairs(plugins) do
            -- An automatic archetype can cast as soon as it is attached.
            call(p,p.resolve_effects)
            call(p,p.start_prefabs)
        end
    end,
    tick=function(tick)
        for _,p in ipairs(plugins) do
            if not p.disabled and tick%4==p.index%4 then call(p,p.collect_objects) end
        end
    end
}

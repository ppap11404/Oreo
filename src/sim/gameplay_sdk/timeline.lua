-- Timelines use simulation frames and a stable tie-breaker (source row).
-- Only the next group has a timer, even for a long timeline. Transform
-- interpolation and rendering stay in the presentation VM on each client.
locals.OnTimelineKey=true
locals.OnTimelineFinished=true
local function timelines(p,env,data)
    local definitions,playing,next_id,count={},{},0,0
    local api={}
    env.Timeline=api
    local limit=128
    p.timeline_room=function() return count<limit and p.ruleTimers<timer_limit end
    for name,source in sorted_pairs(data.timelines or {}) do
        local keys={}
        for i,k in ipairs(source.keys) do keys[i]={key=k,index=i} end
        table.sort(keys,function(a,b)
            if a.key.at==b.key.at then return a.index<b.index end
            return a.key.at<b.key.at
        end)
        definitions[name]={duration=source.duration,keys=keys}
    end
    local function issue(k,c,unit,cell,r)
        local kind=k.kind
        if kind=="event" then return 0 end
        if not cell then return 3 end
        local token,status,unused
        if kind=="anim" then unused,status=vera.spawn_anim(cell,k.asset,c.owner)
        elseif kind=="particle" then unused,status=vera.particles(cell,k.asset)
        elseif kind=="voxel" then unused,status=vera.voxel_anim(cell,k.asset)
        elseif kind=="light" then unused,status=vera.light(unit or cell,k.size)
        elseif kind=="bolt" then unused,status=vera.bolt(c.actor,unit or cell)
        else
            if not unit or not live_unit(unit) then return 3 end
            local viewer=c.viewer or c.owner or 0
            if kind=="scale" then
                token,status=vera.transform(viewer,unit,{frames=k.frames,scale=k.from,to=k.to})
            elseif kind=="rotate" then
                token,status=vera.model_rotate(viewer,unit,k.from,k.frames,k.to)
            elseif kind=="alpha" then
                token,status=vera.transform(viewer,unit,{frames=k.frames,alpha=k.from,to_alpha=k.to})
            elseif kind=="afterimage" then
                token,status=vera.model_afterimage(viewer,unit,k.frames,k.from)
            end
            if token and status==0 then r.tokens[#r.tokens+1]={viewer,token} end
        end
        return status or 3
    end
    function api.stop(id)
        local r=playing[id]
        if not r then return false end
        if r.timer then cancel(p,r.timer) end
        playing[id]=nil
        count=count-1
        for _,v in ipairs(r.tokens) do vera.release_effect(v[1],v[2]) end
        mark(p,"stop."..r.name,id)
        return true
    end
    local function step(r)
        local def=definitions[r.name]
        local c=r.context
        local elapsed=frame-r.start
        while not ending and playing[r.id] and r.next<=#def.keys do
            local entry=def.keys[r.next]
            local k=entry.key
            if k.at>elapsed then break end
            r.next=r.next+1
            local anchor=k.anchor or "cell"
            local unit=(anchor~="cell") and c[anchor] or nil
            local cell=c.cell
            if anchor~="cell" then cell=unit and live_unit(unit) and vera.get(unit,"Cell") or nil end
            local status=issue(k,c,unit,cell,r)
            mark(p,"key."..r.name.."."..(k.name or k.kind).."."..status,r.id)
            notify(p,"OnTimelineKey",{frame=frame,timeline=r.name,id=r.id,context=c,subject=unit or 0,
                cell=cell or 0,at=k.at,index=entry.index,kind=k.kind,name=k.name,value=k.value,status=status})
        end
        if ending or not playing[r.id] then return end
        if elapsed>=def.duration then
            playing[r.id]=nil
            count=count-1
            notify(p,"OnTimelineFinished",{frame=frame,id=r.id,timeline=r.name,context=c})
            return
        end
        local next_key=def.keys[r.next]
        local due=next_key and next_key.key.at or def.duration
        r.timer=schedule(p,due-elapsed,nil,function() step(r) end)
    end
    function api.play(name,context)
        assert(definitions[name],"unknown timeline "..tostring(name))
        assert(count<limit,"timeline quota")
        local c=copy(context or {})
        if c.actor then
            if not live_unit(c.actor) then return nil end
            c.owner=c.owner or vera.get(c.actor,"Owner")
            c.cell=c.cell or vera.get(c.actor,"Cell")
        end
        if c.target and not live_unit(c.target) then return nil end
        if c.cell and not vera.cell_xy(c.cell) then return nil end
        next_id=next_id+1
        local r={name=name,context=c,id=next_id,next=1,start=frame,tokens={}}
        playing[r.id]=r
        count=count+1
        mark(p,"play."..name,r.id)
        step(r)
        return r.id
    end
    function api.elapsed(id)
        local r=playing[id]
        return r and frame-r.start
    end
end
extensions[#extensions+1]={install=timelines}

-- Native due-queue. Time is the simulation tick, never frame rendering or
-- host latency. Backpressure leaves actors ordered in the queue. The Lua
-- side owns the trees and blackboards only.
-- A full last page may carry a cursor even when the result is complete.
-- Probe just one more row at the four-page boundary. An interrupted scan
-- or a non-empty tail is never safe to use for selection.
local function selection_complete(query,cursor,page)
    if cursor==0 then return true end
    query.after=cursor
    if page<4 then return false end
    query.limit=1
    local tail,more,status=vera.find(query)
    return status==0 and #tail==0 and more==0
end
locals.OnBehaviorStep=true
local function behavior(p,env,data)
    local trees,agents,handlers,total={},{},{},0
    local api={success="success",failure="failure",running="running"}
    env.AI=api
    local config=data.aiScheduler or {}
    local quota,steps=config.maxAgents or 4096,config.steps or 32
    local info={active=0,steps=0,lag=0,late=0,peakLag=0,total=0}
    local function stats()
        local r=shallow(info)
        r.active=total
        local oldest=p.records(13)[2]
        r.lag=oldest>=0 and oldest<frame and frame-oldest or 0
        return r
    end
    api.stats=stats
    -- Never execute a callback retrieved from a user-writable API table
    -- during the framework's unguarded end-of-frame measurement pass.
    p.ai_room=function(id) return agents[id]~=nil or total<quota end
    for name,def in sorted_pairs(data.behaviors or {}) do
        local nodes={}
        for i,original in ipairs(def.nodes) do
            local n=copy(original)
            n.index=i
            nodes[n.id]=n
        end
        trees[name]={root=def.root,interval=def.interval or 15,nodes=nodes}
    end
    function api.register(name,fn)
        assert(key(name) and not handlers[name] and type(fn)=="function" and not started,"bad behavior hook")
        handlers[name]=fn
    end
    local function truth(v) return v and "success" or "failure" end
    local function valid(ref) return ref and live_unit(ref) end
    local function range(a,b)
        if not a or not b then return 0x7fffffff end
        return vera.distance(a,b) or 0x7fffffff
    end
    local function acquire(b,radius,tag)
        local at=vera.get(b.actor,"Cell")
        if not at then return false end
        local opt={viewpoint=b.actor,cell=at,radius=radius*256,limit=128,
            where={{"Visible","==",1},{"Relation","==",2},{"Health",">",0}}}
        local best,distance=nil,0x7fffffff
        local x,y=vera.cell_xy(at)
        -- A sparse early page must not hide the closest target on a later
        -- page. Bounded overload is a failed acquisition, never a partial one.
        for page=1,4 do
            local candidates,after,rc=vera.find(opt)
            if rc~=0 then break end
            if #candidates>0 then
                local cells,status=vera.get_many(candidates,{"Cell"})
                if status~=0 then break end
                for i,target in ipairs(candidates) do
                    local u,v=vera.cell_xy(cells[i][1])
                    if u and (not tag or env.Tags.has(target,tag)) then
                        local d=(x-u)*(x-u)+(y-v)*(y-v)
                        if d<distance or d==distance and (not best or target<best) then best,distance=target,d end
                    end
                end
            end
            if selection_complete(opt,after,page) then
                b.target=best
                return best~=nil
            end
        end
        b.target=nil
        return false
    end
    local function order(a,mission,other,cell)
        local b=a.board
        -- Do not reset a unit's firing or locomotion on every tree pass.
        if a.last==mission and a.other==other and a.cell==cell and frame<a.reissue
            and vera.get(b.actor,"Mission")==mission
            and (not other or vera.get(b.actor,"Target")==other) then return true end
        local _,rc=vera.action("SetMission",b.actor,{arg=mission,other=other,cell=cell})
        if rc==0 then
            a.last,a.other,a.cell,a.reissue=mission,other,cell,frame+90
        end
        return rc==0
    end
    local function run(a,id)
        local node=a.tree.nodes[id]
        local kind,b=node.kind,a.board
        a.visited[id]=true
        a.leaf=node
        if kind=="selector" then
            for _,child in ipairs(node.children) do
                local s=run(a,child)
                if s~="failure" then return s end
            end
            return "failure"
        elseif kind=="sequence" then
            for i=a.cursor[id] or 1,#node.children do
                local s=run(a,node.children[i])
                if s=="running" then a.cursor[id]=i return s end
                a.cursor[id]=nil
                if s=="failure" then return s end
            end
            return "success"
        elseif kind=="not" then
            local s=run(a,node.children[1])
            if s=="running" then return s end
            return truth(s=="failure")
        elseif kind=="cooldown" then
            if (a.ready[id] or 0)>frame then return "failure" end
            local s=run(a,node.children[1])
            if s=="success" then a.ready[id]=frame+node.frames end
            return s
        elseif kind=="wait" then
            local due=a.cursor[id] or frame+node.frames
            if frame<due then a.cursor[id]=due return "running" end
            a.cursor[id]=nil
            return "success"
        elseif kind=="healthBelow" then
            local hp,max=vera.get(b.actor,"Health"),vera.get(b.actor,"Strength")
            return truth(hp and max and hp*100<max*node.percent)
        elseif kind=="findEnemy" then return truth(acquire(b,node.radius,node.tag))
        elseif kind=="hasTag" then return truth(env.Tags.has(b.actor,node.name))
        elseif kind=="canCast" or kind=="cast" then
            local def=data.abilities[node.name]
            local target
            if def.target=="unit" then target=b.target
            elseif def.target=="cell" then
                target=valid(b.target) and vera.get(b.target,"Cell") or b.goal
            end
            if kind=="cast" then return truth(env.Ability.cast(b.actor,node.name,target)) end
            return truth(env.Ability.canCast(b.actor,node.name,target))
        elseif kind=="hasTarget" then return truth(valid(b.target))
        elseif kind=="inRange" then
            return truth(valid(b.target) and range(vera.get(b.actor,"Cell"),vera.get(b.target,"Cell"))<=node.radius*256)
        elseif kind=="attack" then return truth(valid(b.target) and order(a,1,b.target))
        elseif kind=="move" or kind=="attackMove" then
            local goal=b[node.point or "goal"]
            if node.point=="target" then goal=valid(b.target) and vera.get(b.target,"Cell") end
            return truth(goal and vera.cell_xy(goal) and order(a,kind=="move" and 2 or 29,nil,goal))
        elseif kind=="guard" then return truth(order(a,5))
        elseif kind=="hunt" then return truth(order(a,15))
        elseif kind=="play" then
            local cell=valid(b.target) and vera.get(b.target,"Cell") or b.goal or vera.get(b.actor,"Cell")
            return truth(env.Timeline.play(node.name,{actor=b.actor,cell=cell,target=b.target,owner=b.owner}))
        end
        local fn=handlers[node.name]
        assert(fn,"unknown AI callback "..node.name)
        local result=call(p,fn,b,frame)
        if result=="running" or result=="success" or result=="failure" then return result end
        return truth(result)
    end
    function api.stop(actor)
        local a=agents[actor]
        if not a then return false end
        agents[actor]=nil
        total=total-1
        p.records(11,actor)
        publish(actor,p.id..":ai.node",nil)
        publish(actor,p.id..":ai.target",nil)
        return true
    end
    function api.board(actor)
        local a=agents[actor]
        if a then return a.board end
    end
    local function evaluate(a)
        local b=a.board
        local actor=a.actor
        if not live_unit(actor) or vera.get(actor,"Owner")~=a.owner then api.stop(actor) return end
        b.actor,b.owner=actor,a.owner
        if b.target and not valid(b.target) then b.target=nil end
        a.visited={}
        local status=run(a,a.tree.root)
        for id in sorted_pairs(a.cursor) do if not a.visited[id] then a.cursor[id]=nil end end
        if agents[actor]~=a then return end
        local node=a.leaf
        if a.previous~=node.index or a.target~=b.target or status~=a.status then
            a.previous,a.target,a.status=node.index,b.target,status
            publish(actor,p.id..":ai.node",node.index)
            publish(actor,p.id..":ai.target",b.target or 0)
            mark(p,"ai."..a.name.."."..node.id.."."..status,actor)
        end
        notify(p,"OnBehaviorStep",{subject=actor,frame=frame,tree=a.name,node=node.id,status=status,target=b.target or 0})
        if agents[actor]==a then
            p.records(10,actor,0,frame+a.tree.interval)
        end
    end
    local function start(actor,name,tree,seed,owner,home)
        api.stop(actor)
        if total>=quota then return false,"quota" end
        local b=copy(seed or {})
        b.actor,b.owner=actor,owner
        b.home=b.home or home
        local a={tree=tree,name=name,actor=actor,owner=b.owner,board=b,cursor={},ready={}}
        p.records(10,actor,0,frame+1+actor%tree.interval)
        agents[actor]=a
        total=total+1
        return true
    end
    function api.start(actor,name,seed)
        local tree=assert(trees[name],"unknown behavior")
        if not live_unit(actor) then return false end
        return start(actor,name,tree,seed,vera.get(actor,"Owner"),vera.get(actor,"Cell"))
    end
    function api.startMany(refs,name,seed)
        local tree=assert(trees[name],"unknown behavior")
        assert(#refs<=256,"AI batch too large")
        local values,rc=vera.get_many(refs,{"Health","Owner","Cell"})
        local n,seen=0,{}
        for i,ref in ipairs(refs) do
            if not seen[ref] then
                seen[ref]=true
                local ok
                if rc~=0 then ok=api.start(ref,name,seed)
                elseif values[i][1]>0 then ok=start(ref,name,tree,seed,values[i][2],values[i][3]) end
                if ok then n=n+1 end
            end
        end
        return n
    end
    function api.stopMany(refs)
        assert(#refs<=256,"AI batch too large")
        local n=0
        for _,actor in ipairs(refs) do if api.stop(actor) then n=n+1 end end
        return n
    end
    p.step_ai=function(tick,floor)
        info.steps=0
        if total==0 then return end
        local cap=remaining()-(config.operations or 125000)
        if floor>cap then cap=floor end
        while info.steps<steps and remaining()>cap and not ending and not p.disabled do
            -- Leave the next actor queued when this plugin is near its
            -- limit. This preserves due-time order on congested frames.
            if p.meterFrame==tick and p.spent>=p.budget*3//4 then break end
            local due=p.records(12,tick,0,1)
            if #due==0 then break end
            info.steps,info.total=info.steps+1,info.total+1
            local lag=tick-due[2]
            if lag>0 then info.late=info.late+1 end
            if lag>info.peakLag then info.peakLag=lag end
            call(p,evaluate,agents[due[1]])
        end
    end
    p.measure_ai=function()
        if total~=0 or info.total~=0 then
            local r=stats()
            for _,key in ipairs({"active","steps","late","total","lag","peakLag"}) do
                publish(-1,p.id..":ai."..key,r[key])
            end
        end
    end
    p.validate_ai=function()
        for _,tree in sorted_pairs(trees) do
            for _,node in sorted_pairs(tree.nodes) do
                if node.kind=="condition" or node.kind=="action" then
                    assert(handlers[node.name],"unregistered AI callback "..node.name)
                end
            end
        end
    end
end
extensions[#extensions+1]={
    install=behavior,
    tick=function(tick)
        -- Rotate the first service slot. Preserve at least half of the
        -- remaining export for synchronous gameplay and ordinary callbacks.
        local floor=remaining()//2
        for i=1,#plugins do
            local p=plugins[1+(tick+i-2)%#plugins]
            if not p.disabled then p.step_ai(tick,floor) end
        end
    end,
    ready=function() for _,p in ipairs(plugins) do p.validate_ai() end end
}

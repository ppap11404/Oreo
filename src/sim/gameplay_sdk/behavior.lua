-- Bounded behavior trees for script-controlled units. One indexed timer
-- per actor. No world scan between evaluations. Queries have an explicit
-- viewpoint, visibility filter and stable-ID tie breaker.
locals.OnBehaviorStep=true
local function behavior(p,env,data)
    local trees,agents,handlers,total={},{},{},0
    local api={success="success",failure="failure",running="running"}
    env.AI=api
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
    local function acquire(b,radius)
        local at=vera.get(b.actor,"Cell")
        if not at then return false end
        local candidates=vera.find{viewpoint=b.actor,cell=at,radius=radius*256,limit=64,
            where={{"Visible","==",1},{"Relation","==",2},{"Health",">",0}}}
        local best,distance=nil,0x7fffffff
        for _,target in ipairs(candidates) do
            local d=range(at,vera.get(target,"Cell"))
            if d<distance or (d==distance and (not best or target<best)) then best,distance=target,d end
        end
        b.target=best
        return best~=nil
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
        elseif kind=="findEnemy" then return truth(acquire(b,node.radius))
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
        if a.timer then cancel(p,a.timer) end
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
            a.timer=schedule(p,a.tree.interval,nil,function() evaluate(a) end)
        end
    end
    function api.start(actor,name,seed)
        local tree=assert(trees[name],"unknown behavior")
        if not live_unit(actor) then return false end
        api.stop(actor)
        assert(total<128,"AI quota")
        local b=copy(seed or {})
        b.actor,b.owner=actor,vera.get(actor,"Owner")
        b.home=b.home or vera.get(actor,"Cell")
        local a={tree=tree,name=name,actor=actor,owner=b.owner,board=b,cursor={},ready={}}
        agents[actor]=a
        total=total+1
        a.timer=schedule(p,1+actor%tree.interval,nil,function() evaluate(a) end)
        return true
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
    install=behavior,ready=function() for _,p in ipairs(plugins) do p.validate_ai() end end
}

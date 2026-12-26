-- The test measures the scheduler. No pathfinding or attack order is issued.
local units,checked,total={},0,0
local steps=Plugin.data("aiScheduler").steps
local goal,checkAt,chunk,pilot
local observed,cursor={},0
AI.register("probe",function(board,now)
    local value=assert(Entity.get(board.actor,"Probe"))
    assert(value.since>0 and value.since<now)
    if value.done==0 then checked=checked+1 end
    assert(Entity.set(board.actor,"Probe",{done=value.done+1}))
    total=total+1
    return true
end)

function on_start()
    local human=assert(vera.humans()[1])
    local camp=vera.find{type="NAHAND",viewpoint=human,where={{"Relation","==",2}}}
    local opponent=vera.get(assert(camp[1]),"Owner")
    assert(vera.set(opponent,"ControlDomains",3)==0)
    pilot=assert(vera.find{type="APOC",owner=human}[1])
    local index=0
    Timer.every(1,function(_,now)
        -- A test can choose the load on frame 1. Ordinary play uses 512.
        if not goal then return end
        local ids,times={},{}
        local large=goal==2048
        for _=1,large and 26 or 12 do
            local x,y
            if large then
                -- Walk the complete isometric diamond of this 48 x 48 map.
                local v,u=index//95,index%95
                x,y=1+(u+1)//2+v,48-u//2+v
            else
                -- The lighter test populates the player's starting viewport.
                x,y=32+index%34,33+index//34
            end
            index=index+1
            local cell=vera.cell(x,y)
            if cell and vera.get(cell,"LandType") then
                local id,rc=Entity.spawn("Agent",human,cell)
                if id and rc==0 and id>0 then
                    units[#units+1]=id
                    ids[#ids+1]=id
                    times[#times+1]=now
                end
            end
            if #units==goal then break end
        end
        if #ids>0 then
            assert(Entity.setColumn(ids,"Probe","since",times))
            assert(AI.startMany(ids,"visit")==#ids)
        end
        assert(index<=4550,"spawned "..#units.." of "..goal)
        if #units==goal then Plugin.trace("spawned",goal) return false end
    end)
end

function on_frame(n)
    if not goal and n>=3 then
        goal=Attributes.get(pilot,"fleet")
        assert(goal==512 or goal==2048,"fleet must be 512 or 2048")
        checkAt,chunk=goal==512 and 121 or 230,goal//32
    end
    local stats=AI.stats()
    assert(stats.steps<=steps,"per-frame step cap exceeded")
    if not goal or n<checkAt then return end
    if n<checkAt+32 then
        local list
        list,cursor=Entity.query({"Probe","#Managed"},cursor,chunk)
        assert(#list==chunk,"incomplete component page")
        local counts=Entity.column(list,"Probe","done")
        for i,id in ipairs(list) do
            assert(not observed[id] and counts[i] and counts[i]>0,"duplicate or idle actor")
            observed[id]=true
        end
        assert((cursor==0)==(n==checkAt+31),"wrong final cursor")
    else
        assert(checked==goal and total==stats.total and stats.active==goal)
        Plugin.trace("seen",checked)
    end
end

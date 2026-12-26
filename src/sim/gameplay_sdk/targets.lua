-- Coordinates here are map cells. Geometry intentionally uses only integers.
-- Equal distances break by stable simulation ID, never by a table's iteration
-- order, viewport or rendering state. Never choose from an incomplete page.
local function distance2(a,b)
    local x,y=vera.cell_xy(a)
    local u,v=vera.cell_xy(b)
    return (x-u)*(x-u)+(y-v)*(y-v)
end
local half_cos_squared={[30]=933013,[45]=853553,[60]=750000,[90]=500000,[120]=250000,[180]=0}
local function within_shape(def,origin,aim,point)
    local shape=def.shape
    if shape=="circle" then return distance2(aim,point)<=def.radius*def.radius end
    local x,y=vera.cell_xy(origin)
    local u,v=vera.cell_xy(aim)
    local a,b=vera.cell_xy(point)
    local dx,dy,px,py=u-x,v-y,a-x,b-y
    local along=dx*px+dy*py
    local axis,squared=dx*dx+dy*dy,px*px+py*py
    if along<0 or axis==0 then return false end
    if shape=="line" then
        local cross=dx*py-dy*px
        return along<=axis and cross*cross<=def.width*def.width*axis
    end
    return squared<=def.range*def.range and along*along*1000000>=half_cos_squared[def.angle]*axis*squared
end
local function targeting(p,env,data)
    local function allowed(unit,d)
        if not d.targetRequired and not d.targetBlocked then return true end
        return env.Tags.matches(unit,d.targetRequired,d.targetBlocked)
    end
    local function collect(d,actor,origin,aim,excluded,chain)
        local relation=d.relation or "enemy"
        local circle=chain or d.shape=="circle"
        local center=circle and aim or origin
        local radius=circle and d.radius or d.range+(d.width or 0)
        local filters={{"Health",">",0},{"Visible","==",1}}
        if relation=="friendly" then
            filters[3]={"Relation","<=",1}
        elseif relation~="any" then filters[3]={"Relation","==",relation_id[relation]} end
        -- Query the bounding square, then test the exact cell-centre shape.
        -- This keeps a unit moving within one tile from flickering at the rim.
        local cx,cy=vera.cell_xy(center)
        local left,top=clamp(cx-radius,0,65535),clamp(cy-radius,0,65535)
        local q={cell=vera.cell(left,top),width=cx+radius-left+1,height=cy+radius-top+1,
            viewpoint=actor,where=filters,limit=128}
        local rows={}
        for page=1,4 do
            local found,after,status=env.Entity.scan(q,{"Cell"})
            if status~=0 then return nil,"query" end
            for _,r in ipairs(found) do
                if not excluded[r.ref] and r.Cell~=0 then
                    local dist=distance2(center,r.Cell)
                    if (chain and dist<=d.radius*d.radius or not chain and within_shape(d,origin,aim,r.Cell))
                        and allowed(r.ref,d) then rows[#rows+1]={id=r.ref,cell=r.Cell,dist=dist} end
                end
            end
            if selection_complete(q,after,page) then
                table.sort(rows,function(a,b) return a.dist<b.dist or a.dist==b.dist and a.id<b.id end)
                return rows
            end
        end
        return nil,"dense"
    end
    local function select_targets(actor,d,target)
        if not env.Entity.alive(actor) then return nil,"actor" end
        -- The actor supplies line of sight for an AI house; a human actor
        -- still resolves to its owner's shroud. Compare ownership by house.
        local owner=vera.get(actor,"Owner")
        local origin=vera.get(actor,"Cell")
        if not owner or not origin or origin==0 then return nil,"actor" end
        local kind,shape=d.target or "self",d.shape or "single"
        local aim,unit
        if kind=="self" then
            unit,aim=actor,origin
        elseif kind=="unit" then
            if not env.Entity.alive(target) or not valid_unit(owner,target,d.relation or "enemy",actor) then return nil,"unit" end
            unit,aim=target,vera.get(target,"Cell")
        else
            if not integer(target,0,(1<<50)-1) or not vera.cell_xy(target) or not vera.get(target,"LandType") then
                return nil,"cell"
            end
            aim=target
        end
        if not aim or aim==0 or (kind~="self" and distance2(origin,aim)>d.range*d.range) then return nil,"range" end
        if (shape=="line" or shape=="cone") and origin==aim then return nil,"direction" end
        local limit=d.limit or 8
        if shape=="single" or shape=="chain" then
            if not allowed(unit,d) then return nil,"target_tags" end
            local out,used={unit},{[unit]=true}
            if shape=="chain" then
                local from=aim
                while #out<limit do
                    local rows,why=collect(d,actor,origin,from,used,true)
                    if not rows then return nil,why end
                    if not rows[1] then break end
                    local r=rows[1]
                    used[r.id],out[#out+1],from=true,r.id,r.cell
                end
            end
            return out,aim
        end
        local rows,why=collect(d,actor,origin,aim,{},false)
        if not rows then return nil,why end
        if #rows==0 then return nil,"empty" end
        local out={}
        for i=1,#rows do
            if i>limit then break end
            out[i]=rows[i].id
        end
        return out,aim
    end
    p.targets=select_targets
    env.Targets={select=function(actor,name,target)
        return select_targets(actor,assert((data.abilities or {})[name],"unknown ability"),target)
    end}
end
extensions[#extensions+1]={install=targeting}

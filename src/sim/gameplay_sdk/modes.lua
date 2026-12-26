local function spawn_object(owner,type_name,cell,mission)
    local id=vera.try_lookup("TechnoType",type_name)
    if not id or not vera.cell_xy(cell) then return nil,3 end
    return vera.action("CreateObject",cell,{id=id,house=owner,arg=mission or 5})
end
-- Modes and ledgers live on simulation frames. The presentation sees
-- published numbers only and can never authorize spending or victory.
local mode_owner, mode_rules
local function resources(p,env,data)
    local defs,ledger={},{}
    local R={}
    env.Resources=R
    function R.define(name,d)
        assert(key(name) and not defs[name] and type(d)=="table","invalid resource")
        local first,cap,regen,period=number(d.initial or 0),number(d.max or 1000000),
            number(d.income or 0),number(d.period or 15)
        assert(first>=0 and cap>=first and period>0,"invalid resource limits")
        defs[name]={first=first,cap=cap,income=regen,period=period}
    end
    for k,v in sorted_pairs(data.resources or {}) do R.define(k,v) end
    local function account(owner,name)
        assert(integer(owner,1<<47,(1<<48)-1),"expected house")
        local d=assert(defs[name],"unknown resource "..tostring(name))
        if not ledger[owner] then ledger[owner]={} end
        local wallet=ledger[owner]
        if wallet[name]==nil then
            wallet[name]=d.first
            publish(owner,p.id..":resource."..name,d.first)
            publish(owner,p.id..":limit."..name,d.cap)
            if d.income~=0 then
                schedule(p,d.period,d.period,function()
                    if vera.get(owner,"IsDefeated")==1 then return false end
                    R.add(owner,name,d.income)
                end)
            end
        end
        return wallet,d
    end
    function R.open(owner)
        for name in sorted_pairs(defs) do account(owner,name) end
    end
    function R.get(owner,name)
        local wallet=account(owner,name)
        return wallet[name]
    end
    local function adjust(owner,name,delta)
        local wallet,d=account(owner,name)
        local old=wallet[name]
        local value=clamp(old+number(delta),0,d.cap)
        if old==value then return end
        wallet[name]=value
        publish(owner,p.id..":resource."..name,value)
        return {subject=owner,name=name,previous=old,value=value,frame=frame}
    end
    function R.add(owner,name,delta)
        local changed=adjust(owner,name,delta)
        if changed then notify(p,"OnResourceChanged",changed) end
        return R.get(owner,name)
    end
    function R.canPay(owner,cost)
        for name,price in sorted_pairs(cost) do
            if number(price)<0 or R.get(owner,name)<price then return false end
        end
        return true
    end
    function R.pay(owner,cost)
        if not R.canPay(owner,cost) then return false end
        local changes={}
        for name,price in sorted_pairs(cost) do changes[#changes+1]=adjust(owner,name,-price) end
        for _,change in ipairs(changes) do notify(p,"OnResourceChanged",change) end
        return true
    end
    function R.transfer(from,to,name,n)
        local _,d=account(to,name)
        if from==to or number(n)<=0 or R.get(from,name)<n or d.cap-R.get(to,name)<n then return false end
        local a=adjust(from,name,-n)
        local b=adjust(to,name,n)
        notify(p,"OnResourceChanged",a)
        notify(p,"OnResourceChanged",b)
        return true
    end
end
local members,heroes,ended={}, {}, false
local function mode(p,env,data)
    local options=data.mode
    if not options then return end
    assert(not mode_owner,"only one mode can own a match")
    mode_owner,mode_rules=p,options
    local M={name=options.id}
    env.Mode=M
    publish(-2,"no_build",options.baseBuilding==false and 1 or 0)
    publish(-2,"no_production",options.production==false and 1 or 0)
    publish(-2,"no_harvest",options.harvest==false and 1 or 0)
    local function entry(owner)
        return assert(members[owner],"house is not participating in this mode")
    end
    function M.join(owner,team)
        assert(integer(owner,1<<47,(1<<48)-1) and vera.get(owner,"Index")~=nil,"invalid house")
        assert(not members[owner] and not ended,"player already joined")
        team=team or vera.get(owner,"Index")+1
        assert(integer(team,1,256),"team out of range")
        members[owner]={team=team,score=0,alive=true}
        env.Resources.open(owner)
        publish(owner,p.id..":score",0)
        publish(owner,p.id..":team",team)
        publish(owner,p.id..":teamScore",M.teamScore(team))
        publish(owner,p.id..":active",1)
        if options.heroOnly then controlled[owner]=0 publish(owner,"@controlled",0) end
    end
    function M.team(owner) return entry(owner).team end
    function M.score(owner) return entry(owner).score end
    function M.teamScore(id)
        local n=0
        for _,s in sorted_pairs(members) do if s.team==id then n=n+s.score end end
        return n
    end
    function M.finish(owner)
        if ended then return false end
        local winner=owner and entry(owner).team or 0
        ended=true
        for h,s in sorted_pairs(members) do
            local won=winner==s.team
            publish(h,p.id..":result",won and 1 or -1)
            local _,rc=vera.action("EndFor",h,{arg=won and 0 or 1})
            assert(rc==0,"could not apply house result")
        end
        for _,q in ipairs(plugins) do notify(q,"OnMatchEnd",{winner=owner or 0,team=winner,frame=frame}) end
        mark(p,"finish",winner)
        stop(owner or 0)
        return true
    end
    function M.award(owner,points)
        local s=entry(owner)
        if ended or not s.alive then return false end
        local old=s.score
        s.score=clamp(s.score+number(points),0,1000000000)
        publish(owner,p.id..":score",s.score)
        vera.action("SetScore",owner,{value=s.score})
        local total=M.teamScore(s.team)
        for h,member in sorted_pairs(members) do
            if s.team==member.team then publish(h,p.id..":teamScore",total) end
        end
        notify(p,"OnScoreChanged",{subject=owner,value=s.score,previous=old,total=total,frame=frame})
        if options.victory=="score" and total>=options.scoreLimit then M.finish(owner) end
        return true
    end
    function M.eliminate(owner)
        local s=entry(owner)
        if ended or not s.alive then return end
        s.alive=false
        eliminated[owner]=true
        heroes[owner]=nil
        publish(owner,p.id..":hero",0)
        publish(owner,p.id..":respawn",nil)
        if options.heroOnly then controlled[owner]=0 publish(owner,"@controlled",0) end
        if options.followCamera then publish(owner,"@follow",0) end
        publish(owner,p.id..":active",0)
        local remaining,team
        for h,t in sorted_pairs(members) do
            if t.alive then
                if team and t.team~=team then return end
                team,remaining=t.team,h
            end
        end
        if options.victory=="lastTeam" then M.finish(remaining) end
    end
    local function set_actor(owner,obj)
        publish(owner,p.id..":hero",obj)
        if options.heroOnly then controlled[owner]=obj publish(owner,"@controlled",obj) end
        if options.followCamera then publish(owner,"@follow",obj) end
    end
    M.spawn=spawn_object
    function M.hero(owner,unit,home)
        assert(entry(owner).alive and live_unit(unit) and vera.get(unit,"Owner")==owner,"expected a live owned hero")
        local kind=vera.get(unit,"Type")
        home=home or vera.get(unit,"Cell")
        assert(vera.cell_xy(home),"expected respawn cell")
        heroes[owner]={id=unit,kind=kind & 0xffffffff,home=home}
        publish(owner,p.id..":respawn",nil)
        set_actor(owner,unit)
    end
    function M.actor(owner)
        return heroes[owner] and heroes[owner].id
    end
    local offsets={{0,0},{0,-1},{1,0},{0,1},{-1,0},{1,-1},{1,1},{-1,1},{-1,-1}}
    p.advance_mode=function(now)
        if ended then return end
        for owner,hero in sorted_pairs(heroes) do
            if entry(owner).alive then
                if hero.id and (not live_unit(hero.id) or vera.get(hero.id,"Owner")~=owner) then
                    hero.id=nil
                    set_actor(owner,0)
                    if options.respawnFrames and options.respawnFrames>0 then
                        hero.due=now+options.respawnFrames
                        publish(owner,p.id..":respawn",hero.due)
                    elseif options.victory=="lastTeam" then M.eliminate(owner) end
                end
                if hero.due and now>=hero.due and not ended then
                    for _,off in ipairs(offsets) do
                        local cell=vera.offset_cell(hero.home,off[1],off[2])
                        local id=cell and vera.action("CreateObject",cell,{id=hero.kind,house=owner,arg=5})
                        if id and id>0 then
                            hero.id,hero.due=id,nil
                            set_actor(owner,id)
                            publish(owner,p.id..":respawn",nil)
                            notify(p,"OnRespawn",{house=owner,subject=id,cell=cell,frame=now})
                            break
                        end
                    end
                    if not hero.id then hero.due=now+15 publish(owner,p.id..":respawn",hero.due) end
                end
            end
        end
        if options.victory=="survive" and now>=p.deadline then
            for owner,s in sorted_pairs(members) do
                if s.alive then return M.finish(owner) end
            end
            M.finish(nil)
        end
    end
end
locals.OnRespawn=true
extensions[#extensions+1]={
    install=function(p,env,data)
        resources(p,env,data)
        mode(p,env,data)
    end,
    start=function()
        if not mode_owner then return end
        local p=mode_owner
        if mode_rules.victory and mode_rules.victory~="engine" then
            p.env.Events.on("BeforeDefeat",function(e)
                local member=members[e.house]
                if member and member.alive and not ended then return 0 end
            end)
        end
        if mode_rules.autoJoin~=false then
            local humans=vera.humans()
            for _,h in ipairs(humans) do p.env.Mode.join(h,mode_rules.cooperative and 1 or nil) end
        end
        p.deadline=frame+(mode_rules.duration or 0)
        publish(0,p.id..":deadline",p.deadline)
    end,
    tick=function(now)
        if mode_owner then mode_owner.advance_mode(now) end
    end
}

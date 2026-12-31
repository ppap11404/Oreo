local book=UI.content
local data,folded,page={},false,1
local notice,expiry
local labels={"新目标","已完成","未达成"}
local colors={"#9BEAE3","#8BE6A9","#FFAD9B"}
local function show(id,on) UI.set(id,"hidden",not on) end
-- A covered objective may still change. Keep the strip below the folded
-- ledger or the current page. Let all clicks pass through to the battlefield.
local function notify(now)
    if notice and now>=expiry then notice=nil end
    local visible=notice and (folded or notice.page~=page)
    for _,k in ipairs({"alertBox","alert","alertTime"}) do show(k,visible) end
    if not visible then return end
    local y=folded and 66 or 250
    local state=notice.state
    local d=book.goals[notice.index]
    local tag=state==1 and d.kind=="side" and "新支线" or labels[state]
    local color=state==1 and d.kind=="side" and "#FFCC85" or colors[state]
    UI.set("alertBox","y",y)
    UI.set("alert","y",y+6)
    UI.set("alertTime","y",y+39)
    UI.set("alertTime","w",1+315*(expiry-now)//3200)
    UI.set("alertTime","background",color)
    UI.set("alert","color",color)
    UI.set("alert","text",tag.."  ·  "..d.title)
end
local function paint()
    local list={}
    for i,d in ipairs(book.goals) do
        if (data[i] or 0)>=1000000 then
            list[#list+1]=i
            if notice and notice.index==i then notice.page=1+(#list-1)//4 end
        end
    end
    local pages=(#list+3)//4
    if page>pages then page=1 end
    for _,id in ipairs({"card","cap","title","fold"}) do show(id,#list>0) end
    show("pages",not folded and pages>1)
    UI.set("pages","text",page.."/"..pages.."  >")
    UI.set("fold","text",folded and "+" or "-")
    UI.set("title","text",book.title or "行动目标")
    local count=folded and 0 or #list-(page-1)*4
    UI.set("card","h",46+46*(count>4 and 4 or count))
    for slot=1,4 do
        local i=list[(page-1)*4+slot]
        local visible=not folded and i~=nil
        for _,k in ipairs({"name","state","track","meter"}) do show(k..slot,visible) end
        local target=visible and book.goals[i].waypoint~=nil
        show("group"..slot,visible and not target)
        show("focus"..slot,target)
        if visible then
            local d,value,state=book.goals[i],data[i]%1000000,data[i]//1000000
            local main=d.kind=="main"
            local color=state==2 and "#8BE6A9" or (state==3 and "#FF9579" or (main and "#84DEE4" or "#FFCC85"))
            local status=state==2 and "完成" or (state==3 and "失败" or "进行中")
            if state==1 and d.max then
                if d.timer then
                    status=value>=3600 and string.format("%d:%02d:%02d",value//3600,value//60%60,value%60)
                        or string.format("%02d:%02d",value//60,value%60)
                elseif d.max>999 then
                    status=(100*value//d.max).."%"
                else status=value.." / "..d.max end
            end
            local badge=(target and "focus" or "group")..slot
            UI.set(badge,"text",main and "主线" or "支线")
            UI.set(badge,"color",color)
            if target then UI.set(badge,"arg",i) end
            UI.set("name"..slot,"text",d.title)
            UI.set("name"..slot,"color",state==1 and "#EDF4F5" or "#9AB3BD")
            UI.set("name"..slot,"tooltip",d.hint or "")
            UI.set("state"..slot,"text",status)
            UI.set("state"..slot,"color",color)
            local width=state==1 and (d.max and 286*value//d.max or 0) or 286
            show("meter"..slot,width>0)
            UI.set("meter"..slot,"w",width>0 and width or 1)
            UI.set("meter"..slot,"background",color)
        end
    end
end
-- A collapsed ledger does not hide world objectives. Keep unit tracking
-- independent of row subscriptions, including in a full 20-goal campaign.
local function markers()
    local pins={}
    for i,d in ipairs(book.goals) do
        local p=d.marker
        if p and (data[i] or 0)//1000000==1 then
            local text=p.text or d.title
            if p.progress then
                local v=data[i]%1000000
                local status
                if d.timer then
                    status=v>=3600 and string.format("%d:%02d:%02d",v//3600,v//60%60,v%60)
                        or string.format("%02d:%02d",v//60,v%60)
                else
                    status=d.max>999 and ((100*v//d.max).."%") or (v.."/"..d.max)
                end
                text=text.." "..status
            end
            pins[#pins+1]={id=d.id,kind="marker",icon=p.icon,text=text,start=0,
                color=p.color or (d.kind=="side" and "#FFCC85" or "#84DEE4"),
                waypoint=d.waypoint,bind="global.@track"..i,lift=p.lift,edge=p.edge~=false}
        end
    end
    UI.callouts(pins)
end
local localTime=0
for i=1,#book.goals do
    UI.onChange("global.row"..i,function(v,old,ctx)
        local state=v//1000000
        if state==0 and notice and notice.index==i then notice=nil end
        if old and state>0 and state~=old//1000000 then
            notice,expiry={index=i,state=state},ctx.ms+3200
        end
        data[i]=v
    end)
end
-- Registered after the rows so a batch of changes repaints only once.
local function redraw() paint() notify(localTime) end
UI.onChange("global.revision",function(_,_,ctx) localTime=ctx.ms redraw() markers() end)
-- Up to 20 row subscriptions, one revision, three for local navigation.
-- The first sample after opening a save is history, not a new click.
local focusRow,focusActor
UI.onChange("house.focusRow",function(n) focusRow=n end)
UI.onChange("house.@focusActor",function(n) focusActor=n end)
UI.onChange("house.focusSerial",function(serial,old)
    local d=book.goals[focusRow]
    if not old or serial<=0 or not d or not d.waypoint then return end
    UI.scene{mode="focus",camera={{at=0,waypoint=d.waypoint,follow=focusActor or 0}}}
end)
UI.onUpdate(80,function(ctx)
    localTime=ctx.ms
    if notice then notify(localTime) end
end)
UI.on("fold",function() folded=not folded redraw() end)
UI.on("pages",function() page=page+1 redraw() end)

-- These controls are reused, independent of the number of story nodes.
local book=UI.content
local log,faces={},{}
local serial,page,reading,automatic,deadline=0,0,0,false,0
local since,delay,body,shown=0,book.typingMs or 40,{},0
local instant=delay==0
local lineVoice=""
local frameMs=book.frameMs or 32
local card=false
local titleParts={"slate","slateSide","slateTop","slateTitle","slateBody","slateTrack","slateTime"}
local frame={"surface","glass","edge","nameBar","speaker","station","channel","rule","line1","line2","line3"}
local function visible(id,on) UI.set(id,"hidden",not on) end
local function text(id,s) UI.set(id,"text",s) end
local ids={}
for id in pairs(book.cast) do ids[#ids+1]=id end
table.sort(ids)
for _,id in ipairs(ids) do
    local c=book.cast[id]
    if c.portrait then
        faces[id]=c.portrait
    end
end
UI.create{id="callSign",kind="label",anchor="bottom",x=-289,y=90,w=112,h=40,color="#09212D",hidden=true}

-- Direction is local. Subject slots are populated by the map's simulation
-- plugin. A missing actor always leaves a valid waypoint in the shot.
local subjects={}
for slot=1,4 do
    UI.onChange("global.@subject"..slot,function(value) subjects[slot]=value end)
end
-- Local presentation only. The host follows live actors and applies
-- visibility, the cinematic mask, collision avoidance and frame expiry.
if book.bubbles and #book.bubbles>0 then
    local phrases,times={},{}
    for i=1,4 do
        UI.onChange("global.phrase"..i,function(v) phrases[i]=v end)
        UI.onChange("global.said"..i,function(v) times[i]=v end)
    end
    UI.onChange("global.chatter",function()
        local list={}
        for i=1,4 do
            local b=book.bubbles[phrases[i]]
            if b then
                list[#list+1]={id=b.id,kind="bubble",text=b.text,speaker=b.speaker,color=b.color,
                    start=times[i] or 0,frames=b.frames,lift=b.lift,waypoint=b.waypoint,
                    bind=b.subject and ("global.@actor"..i) or nil}
            end
        end
        UI.callouts(list)
    end)
end
local started=0
UI.onChange("global.started",function(v) started=v end)
local function direct(n)
    local plan=n and n.shot
    if not plan then UI.scene{mode="stop"} return end
    local t={mode=plan.mode,frames=plan.frames or n.frames or 90,start=started,
        filter=plan.filter,keep=plan.keep==true}
    if t.mode=="movie" and not n.required then t.skip="skip" end
    if plan.camera then
        t.camera={}
        for i,k in ipairs(plan.camera) do
            t.camera[i]={at=k.at,waypoint=k.waypoint,x=k.x,y=k.y,curve=k.curve,
                zoom=k.zoom,playerZoom=k.playerZoom,follow=subjects[k.subject] or 0}
        end
    end
    if plan.weather then
        t.weather={}
        for i,k in ipairs(plan.weather) do
            local frame={}
            local function merge(values)
                for field,value in pairs(values) do
                    if field=="args" then
                        frame.args=frame.args or {}
                        for name,n in pairs(value) do frame.args[name]=n end
                    elseif field~="sky" then frame[field]=value end
                end
            end
            if k.sky then merge(book.skies[k.sky]) end
            merge(k)
            t.weather[i]=frame
        end
    end
    UI.scene(t)
end

-- A compact intercom along the edge of the picture leaves the action clear.
-- The ordinary panel returns for branching, archived pages and battle radio.
local compact,expired=false,false
local boxes={
    surface={0,0,712,90},glass={0,88,712,2},edge={-305,7,76,76},
    nameBar={-249,58,3,17},speaker={-202,54,76,24},station={-46,54,212,24},
    channel={269,54,138,24},rule={53,52,594,1},
    line1={53,30,594,22},line2={53,8,594,22},line3={53,0,594,22},
    history={16,17,70,30},typing={88,17,70,30},autoplay={160,17,70,30},
    replay={232,17,70,30},callSign={-305,23,90,40}
}
for _,face in pairs(faces) do boxes[face]={-305,8,74,74} end
local defaults={}
for id,_ in pairs(boxes) do
    local w=by_id[id]
    defaults[id]={w.x,w.y,w.w,w.h}
end
local function layout(movie)
    if compact==movie then return end
    compact=movie
    for _,key in ipairs({"history","typing","autoplay","replay"}) do
        UI.set(key,"anchor",compact and "top-left" or "bottom")
    end
    for id,v in pairs(compact and boxes or defaults) do
        for i,field in ipairs({"x","y","w","h"}) do UI.set(id,field,v[i]) end
    end
end

-- A reusable location slate. Its progress is tied to the simulation clock.
local function title(n)
    card=n and n.op=="card" or false
    for _,key in ipairs(titleParts) do visible(key,card) end
    if not card then return end
    text("slateTop",n.caption)
    text("slateTitle",n.title)
    text("slateBody",n.text)
    UI.set("slateTime","w",1)
end
local breakAt=0
local function balanced()
    if #body<=27 then return #body end
    local half=(#body+1)//2
    for radius=0,8 do
        for _,i in ipairs({half-radius,half+radius}) do
            if i<=30 and #body-i<=30 and ("，。；！？、"):find(body[i],1,true) then return i end
        end
    end
    return half
end
local function write(count)
    if shown==count then return end
    shown=count
    local pos=1
    for i=1,3 do
        local last=compact and (i==1 and breakAt or #body) or pos+21
        -- Do not strand Chinese terminal punctuation at the next line.
        if body[last+1] and ("，。；！？、”）："):find(body[last+1],1,true) then last=last-1 end
        local stop=last<count and last or count
        text("line"..i,pos<=stop and table.concat(body,"",pos,stop) or "")
        pos=last+1
    end
end
local function refresh()
    local entry=reading>0 and log[reading] or 0
    local n=book.nodes[entry>0 and entry//4 or page]
    local reply=entry%4
    title(n)
    local active=n~=nil and not card
    local archived=reading>0
    local choice=active and not archived and n.op=="choice"
    local speaking=active and not archived and not choice
    local movie=not expired and (card or speaking) and n.shot and n.shot.mode=="movie" or false
    layout(movie and speaking)
    for _,id in ipairs(frame) do visible(id,active) end
    if compact then visible("glass",false) visible("rule",false) end
    for id,name in pairs(faces) do visible(name,active and reply==0 and n.who==id) end
    visible("callSign",active and (reply>0 or not faces[n.who]))
    visible("archive",not active and not card and (log[1] or 0)>0)
    lineVoice=(active and reply==0 and n.voice) or ""
    visible("replay",lineVoice~="")
    visible("history",active and not archived)
    visible("earlier",archived)
    visible("later",archived)
    visible("back",archived)
    visible("advance",speaking or (card and not n.required))
    UI.set("advance","arg",serial*8)
    UI.set("advance","text",card and "进入  J" or "继续   J")
    UI.set("advance","anchor",movie and "top-right" or (card and "bottom-left" or "bottom"))
    UI.set("advance","y",movie and 17 or (card and 100 or 30))
    UI.set("advance","h",movie and 30 or 34)
    visible("autoplay",speaking)
    visible("skip",(speaking or (movie and card)) and not n.required)
    UI.set("skip","arg",serial*8+4)
    UI.set("skip","text",movie and "长按 Esc 跳过" or "跳读")
    UI.set("skip","anchor",movie and "top-right" or "bottom")
    UI.set("skip","w",movie and 142 or 86)
    UI.set("skip","x",movie and 16 or 146)
    UI.set("skip","y",movie and 17 or 30)
    UI.set("skip","h",movie and 30 or 34)
    visible("typing",speaking)
    for i=1,3 do
        local id="answer"..i
        local o=choice and n.options[i]
        visible(id,o)
        if o then
            text(id,o.text)
            local width=#n.options==2 and 226 or 148
            UI.set(id,"w",width)
            UI.set(id,"x",-93+width//2+(i-1)*(width+8))
            UI.set(id,"arg",serial*8+i)
        end
    end
    body,shown={},-1
    if movie then
        UI.set("advance","x",n.required and 16 or 163)
        UI.set("advance","w",108)
    elseif card then
        UI.set("advance","x",355)
        UI.set("advance","w",108)
    end
    if not active then return end
    local c=book.cast[n.who]
    local color=c.color or "#8AE8D9"
    for _,k in ipairs({"glass","nameBar","edge"}) do UI.set(k,"background",color) end
    UI.set("speaker","color",color)
    text("speaker",reply>0 and "指挥官" or c.name)
    text("callSign",reply>0 and "   指 挥 官" or c.name)
    text("station",reply>0 and "已发送的指令" or c.role)
    text("channel",archived and ("记录   0"..reading) or (choice and "等待指令" or "通话中"))
    local s=reply>0 and n.options[reply].text or n.text
    for _,code in utf8.codes(s) do body[#body+1]=utf8.char(code) end
    breakAt=compact and balanced() or 0
    write((archived or instant or choice) and #body or 1)
    UI.set("earlier","disabled",(log[reading+1] or 0)==0)
    UI.set("later","disabled",reading<=1)
    UI.set("skip","arg",serial*8+4)
    UI.set("autoplay","arg",serial*8+(automatic and 0 or 1))
    text("autoplay",automatic and "自动" or "手动")
    text("typing",instant and "整句" or "逐字")
    if compact then return end
    if speaking and n.required then UI.set("advance","x",236) UI.set("advance","w",266)
    else UI.set("advance","x",284) UI.set("advance","w",170) end
end

for i=1,6 do
    UI.onChange("global.log"..i,function(value) log[i]=value end)
end
UI.onChange("global.automatic",function(v)
    automatic=v==1
    UI.set("autoplay","arg",serial*8+(automatic and 0 or 1))
    text("autoplay",automatic and "自动" or "手动")
end)
UI.onChange("global.endTick",function(v) deadline=v end)
UI.onChange("global.page",function(v)
    page=v
    if v==0 then
        reading=0
        refresh()
        UI.voice("")
        direct(nil)
    end
end)
UI.onChange("global.serial",function(v,_,ctx)
    serial,since,reading,expired=v,ctx.ms,0,false
    refresh()
    direct(book.nodes[page])
    UI.voice(lineVoice)
end)
UI.onUpdate(40,function(ctx)
    if page==0 then return end
    local n=book.nodes[page]
    -- Match the director clock. The HUD sees the state after on_frame(N) commits.
    local frame=ctx.frame>0 and ctx.frame-1 or 0
    if not expired and n.shot and n.shot.mode=="movie" and frame>=started+(n.shot.frames or n.frames or 90) then
        expired=true
        if reading==0 then refresh() write(#body) end
    end
    if reading>0 then return end
    if card then
        local frames=book.nodes[page].frames
        local length=(frame+frames-deadline)*460//frames
        UI.set("slateTime","w",length<1 and 1 or (length>460 and 460 or length))
        return
    end
    if deadline>0 then
        local left=((deadline-frame)*frameMs+999)//1000
        text("channel","剩余  "..(left>0 and left or 0).." 秒")
    end
    if not instant and shown<#body then
        local count=1+(ctx.ms-since)//delay
        write(count<#body and count or #body)
    end
end)
local function history()
    if (log[1] or 0)>0 then reading=1 refresh() UI.voice("") end
end
UI.on("archive",history)
UI.on("replay",function() UI.voice(lineVoice) end)
UI.on("history",history)
UI.on("earlier",function()
    if (log[reading+1] or 0)>0 then reading=reading+1 refresh() UI.voice("") end
end)
UI.on("later",function()
    if reading>1 then reading=reading-1 refresh() UI.voice("") end
end)
UI.on("back",function() reading=0 refresh() write(#body) UI.voice("") end)
UI.on("typing",function()
    instant=not instant or delay==0
    text("typing",instant and "整句" or "逐字")
    write(#body)
end)

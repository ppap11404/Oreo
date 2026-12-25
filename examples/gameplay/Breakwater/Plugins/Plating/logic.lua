-- Independent armor provider. Its only public surface is this small API.
local equipped={}
Plugin.provide("equip",function(args)
    local old=equipped[args.house]
    if old then
        Events.off(old.handler)
        Attributes.clear(old.actor)
    end
    local actor=args.actor
    local handle=Events.on("BeforeDamage",function(e)
        if e.previous<=0 then return end
        local used=Attributes.get(actor,"shield")
        if used>e.previous then used=e.previous end
        if used==0 then return end
        Attributes.add(actor,"shield",-used)
        Plugin.trace("absorb",used)
        return e.previous-used
    end,{target=actor})
    equipped[args.house]={actor=actor,handler=handle}
    return Attributes.get(actor,"shield")
end)
Plugin.provide("read",function(actor)
    return Attributes.get(actor,"shield")
end)
Plugin.provide("charge",function(actor)
    return Attributes.set(actor,"shield",120)
end)

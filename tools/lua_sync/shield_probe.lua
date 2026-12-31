-- Appended to NetworkLab only by the opt-in local --shield test.
local start_lab=on_start
function on_start()
    start_lab()
    local humans=vera.humans()
    table.sort(humans)
    local victim=assert(vera.find{owner=humans[1],type="AMCV"}[1],"expected AMCV")
    local attacker=assert(vera.find{owner=humans[2],where={{"Health",">",0}}}[1])
    local warhead=assert(vera.try_lookup("Warhead","SA"))
    local count=0
    local function check(hp,health)
        assert(vera.get(victim,"ShieldHP")==hp and vera.get(victim,"Health")==health)
    end
    local function hit(amount)
        local _,rc=vera.action("Damage",victim,{id=warhead,value=amount,other=attacker})
        assert(rc==0)
    end
    Events.on("OnShieldBroken",function(e)
        count=count+1
        assert(count==1 and e.subject==victim and e.other==attacker)
        assert(e.hpBefore==40 and e.absorbed==40 and e.overflow==30 and e.reason==0)
        check(0,470)
        Plugin.log("SDK_SHIELD_BREAK "..e.frame.." "..victim.." "..attacker)
    end,{target=victim})
    Timer.after(8,function() check(100,500) hit(60) end)
    Timer.after(12,function() check(40,500) assert(count==0) hit(70) end)
    Timer.after(18,function()
        check(0,470)
        assert(count==1)
        Plugin.log("SDK_SHIELD_OK")
    end)
end

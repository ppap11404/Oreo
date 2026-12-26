-- Appended to a disposable copy of Prism. Both pilots are actual human
-- houses. Fire a normal enemy tank shell before the hero weapons unlock.
local start_duel=on_start
function on_start()
    start_duel()
    local humans=vera.humans()
    assert(#humans==2)
    local pilot=assert(Mode.actor(humans[1]))
    local at=vera.get(pilot,"Cell")
    local gun=assert(Mode.spawn(humans[2],"HTNK",vera.offset_cell(at,4,0)))
    local hull,health=vera.get(pilot,"Health"),vera.get(gun,"Health")
    Timer.after(3,function() assert(Ability.cast(pilot,"Mirror")) end)
    Timer.after(9,function()
        local _,rc=vera.action("SetMission",gun,{arg=1,other=pilot})
        assert(rc==0)
    end)
    Timer.after(52,function()
        local r=assert(Entity.get(pilot,"Reactor"))
        Plugin.log("AEGIS_SHOT "..r.returned.." "..r.outbound.." "..r.flashes.." "..r.absorbed..
            " "..health.." "..vera.get(gun,"Health").." "..hull.." "..vera.get(pilot,"Health"))
    end)
end

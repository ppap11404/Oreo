"""Play and audit a real offline battle with Forge.

    python -m tools.forge_examples.player --studio PATH --data PATH

The bot receives only player.* responses. The test harness, separately, may
inspect a checkpoint or replay. No game window, audio, listener or network.
"""
from __future__ import annotations

import argparse
import base64
import json
from pathlib import Path
import subprocess
import sys
import tempfile

if __package__:
    from .workflow import connect, hashes, require
else:
    from workflow import connect, hashes, require

MAP = "project/Practice.map"
STARTS = [[36, 49], [74, 49]]  # public map briefing
SETUP = dict(map=MAP, seed=487, trace=False,
             battle=dict(country="America", opponent="Russia", difficulty="easy",
                         shortGame=True, superWeapons=True, fogOfWar=True))


def setup_project(studio, data, project):
    """Generate a clean duel plus separate, labelled order test fixtures."""
    project.parent.mkdir(parents=True)
    subprocess.run([studio, "--mod", project, "--new", "--json"], cwd=project.parent,
                   stdout=subprocess.DEVNULL, check=True,
                   creationflags=getattr(subprocess, "CREATE_NO_WINDOW", 0))
    maps = project / "Maps"
    maps.mkdir(exist_ok=True)

    def prop(kind, name, x, y, owner="human", **extra):
        return dict(kind=kind, type=name, at=[x, y], owner=owner, **extra)

    def facility(name, x, y, **extra):
        return prop("building", name, x, y, "Neutral", transferToSlot=0, **extra)

    fixtures = [
        facility("NANRCT", 25, 48), facility("GAPOWR", 30, 47, health=90),
        facility("GAPILE", 27, 44), facility("GAPILE", 31, 44),
        facility("AMRADR", 27, 54), facility("GACSPH", 33, 54),
        prop("unit", "FV", 44, 49), prop("infantry", "E1", 43, 49),
        prop("infantry", "ENGINEER", 43, 53), prop("building", "CAOILD", 45, 53, "Neutral"),
        prop("infantry", "E1", 43, 59), prop("building", "CACHIG03", 45, 59, "Neutral"),
        prop("infantry", "GHOST", 43, 41), prop("building", "NAHAND", 45, 41, "computer"),
    ]
    with connect(studio, data, project) as call:
        def generate(name, objects):
            spec = call("map.describe")["examples"]["range"]
            spec.update(name=name, homeOre=not objects, starts=STARTS, objects=objects)
            if objects:
                spec["constraints"] = {}
            generated = call("map.generate", {"spec": spec})
            require(generated["report"]["ok"], f"Could not generate {name}")
            (maps / f"{name}.map").write_bytes(base64.b64decode(generated["base64"], validate=True))

        generate("Practice", [])
        generate("Visibility", [prop("unit", "MGTK", 41, 49, "Neutral")])
        generate("Orders", fixtures)


def ids(rows):
    return [row["id"] for row in rows]


def dist(a, b):
    return sum((x - y) ** 2 for x, y in zip(a, b))


class Pilot:
    """A player-only policy. No direct map, replay or debug state reads."""

    def __init__(self, call, verbose=False):
        self._rpc = call
        self.verbose = verbose
        self.state = None
        self.steps = 0
        self.orders = 0
        self.stale = 0
        self.income = 0

    def request(self, method, **args):
        return self._rpc("player." + method, args)

    def log(self, text):
        if self.verbose:
            print(f"frame {self.state['frame']:>5} | {self.state['credits']:>6} | {text}",
                  file=sys.stderr, flush=True)

    def start(self):
        self.state = self.request("open", **SETUP)
        self.step(2)
        require(self.state["fogOfWar"], "Player fog is disabled")
        require(self.state["credits"] == 10000, "Unexpected opening credits")
        require(len(self.own()) == 1 and self.own("AMCV"), f"Expected one MCV: {self.own()}")
        require(not self.visible_enemies(), "Enemy exposed at spawn")
        self.home = self.own()[0]["cell"]
        self.goal = max(STARTS, key=lambda c: dist(c, self.home))
        self.log(f"MCV at {self.home}")

    def step(self, frames, *orders, combat=False):
        result = self.request("step", frames=frames, orders=orders)
        # A legal command can still lose its target between the paused
        # preflight and Queue_AI. Only ignore that specific combat race.
        failed = [r for r in result["firstReceipts"] if r["applied"] is False]
        stale = (combat and result["submitted"] and failed and
                 all(r["reason"] in {"Gone", "IllegalTarget"} for r in failed))
        require(result["ok"] or stale, f"Frame {result['frame']} {orders}: "
                f"{result['checks']} {result['firstReceipts']}")
        require(len(result["firstReceipts"]) == len(orders), "Lost command receipts")
        self.stale += len(failed)
        self.state = result
        self.steps += 1
        self.orders += len(orders)
        return result

    def own(self, kind=None):
        return [e for e in self.state["entities"]
                if e["relation"] == "self" and (kind is None or e["type"] == kind)]

    def visible_enemies(self):
        return [e for e in self.state["entities"] if e["relation"] == "enemy"]

    def check(self, *orders):
        return self.request("check", orders=orders)["checks"]

    def wait(self, condition, *, timeout=1600, interval=20):
        stop = self.state["frame"] + timeout
        while not condition() and not self.state["ended"] and self.state["frame"] < stop:
            self.step(interval)
        require(condition(), f"Timeout at frame {self.state['frame']}: "
                f"{self.state['queue']} {self.state['credits']} {self.own()}")

    def allowed(self, kind):
        return any(q["type"] == kind and q["allowed"] for q in self.state["catalog"])

    def deploy(self):
        actor = self.own("AMCV")[0]
        require(actor["control"]["canDeploy"], f"Cannot deploy at start: {actor}")
        self.step(30, dict(op="deploy", actor=actor["id"]))
        self.wait(lambda: self.own("GACNST") and self.allowed("GAPOWR"))
        self.log("Deployed construction yard")

    def queue_test(self):
        order = dict(op="produce", type="GAPOWR")
        initial = self.state["credits"]
        self.step(18, order)
        self.step(2, dict(op="pause", type="GAPOWR"))
        paused = self.state["queue"][0]
        self.step(16)
        require(self.state["queue"][0]["progress"] == paused["progress"], "Paused queue advanced")
        check = self.check(order)[0]
        require(check["allowed"] and check["advice"]["resume"], f"Incorrect resume: {check}")
        self.step(16, order)
        require(self.state["queue"][0]["progress"] > paused["progress"], "Failed to resume")
        self.step(4, dict(op="cancel", type="GAPOWR", all=True))
        require(not self.state["queue"] and self.state["credits"] == initial,
                f"Cancel/refund failed: {self.state['queue']} {self.state['credits']}")
        self.log("Queue pause, resume and refund verified")

    def build(self, kind, offset):
        self.wait(lambda: self.allowed(kind))
        self.step(50, dict(op="produce", type=kind))
        self.wait(lambda: any(x["type"] == kind and x["readyToPlace"] for x in self.state["queue"]))
        near = [n + delta for n, delta in zip(self.home, offset)]
        options = self.request("placeOptions", type=kind, near=near, radius=12, limit=32)
        require(options["placements"], f"No valid site for {kind} near {near}")
        cell = options["placements"][0]["cell"]
        blocked = dict(op="place", type=kind, cell=self.own("GACNST")[0]["cell"])
        unseen = dict(op="place", type=kind, cell=self.goal)
        a, b = self.check(blocked, unseen)
        require(not a["allowed"] and b.get("code") == "UnseenFoundation",
                f"Invalid placement checks: {a} {b}")
        self.step(32, dict(op="place", type=kind, cell=cell))
        self.wait(lambda: self.own(kind) and not self.own(kind)[0]["building"]["constructing"])
        self.log(f"{kind} placed at {cell}")
        return self.own(kind)[0]

    def economy(self, count):
        self.build("GAPOWR", [-5, -3])
        require(self.state["power"]["output"] > 0, "No power output")
        barracks = self.build("GAPILE", [4, -4])
        self.step(4, dict(op="rally", actor=barracks["id"],
                          cell=[self.home[0] + 6, self.home[1] - 1]))
        require(self.own("GAPILE")[0]["building"]["rally"], "No committed rally point")
        # The barracks and construction yard work in parallel. Account for
        # invoices before checking delivery of the first load of ore.
        bills = {"GAREFN": 1, "E1": count}
        costs = {v["type"]: v["price"] for v in self.state["catalog"]}
        self.expected = self.state["credits"] - sum(costs[k] * v for k, v in bills.items())
        self.step(10, *[dict(op="produce", type="E1") for _ in range(count)])
        self.build("GAREFN", [4, 1])
        self.wait(lambda: self.own("CMIN"))
        miner = self.own("CMIN")[0]
        x, y = self.home
        area = self.request("observe", area=[x - 14, y - 14, 29, 29], catalog=False)
        mines = sorted((c["cell"] for c in area["cells"] if c.get("ore")),
                       key=lambda cell: dist(cell, miner["cell"]))
        require(mines, "No visible home ore after placing refinery")
        commands = [dict(op="harvest", actor=miner["id"], cell=c) for c in mines[:32]]
        choices = [o for o, r in zip(commands, self.check(*commands)) if r["allowed"]]
        require(choices, f"Cannot harvest visible ore at {mines} with {miner}")
        self.step(20, choices[0])
        self.log(f"Harvest order to {choices[0]['cell']}")

    def force(self, count):
        # A real factory creates the troops, including dispatch through PLACE.
        self.wait(lambda: len(self.own("E1")) == count, timeout=3000)
        army = ids(self.own("E1"))
        self.step(3, dict(op="select", actors=army))
        self.step(3, dict(op="group", actors=army, group=1))
        require(sorted(self.state["groups"][1]) == sorted(army), "Group assignment failed")
        self.step(3, dict(op="select", actors=[]))
        self.step(3, dict(op="recall", group=1))
        require(all(e["control"]["selected"] for e in self.own("E1")), "Group recall failed")
        # An exhausted cursor must be independent from any pending
        # superweapon selection. Page over more than one visible actor.
        page_ids = []
        cursor = 0
        for _ in range(len(army) + 1):
            page = self.request("observe", relation="self", type="E1", limit=1,
                                after=cursor, catalog=False)
            require("catalog" not in page and len(page["entities"]) == 1,
                    "Incorrect player page")
            page_ids.extend(ids(page["entities"]))
            if page["after"] is None:
                break
            require(page["after"] == page_ids[-1] and page["after"] > cursor,
                    "Player cursor must advance by visible ID")
            cursor = page["after"]
        require(page_ids == army, "Lost or duplicated a unit during player pagination")
        self.log(f"Produced and grouped {count} infantry")

    def fight(self):
        # Advance towards the public starting point. Deploy infantry at
        # close range, then pack up and reacquire when sight changes.
        intended = {}
        contacts = set()
        self.step(40, *[dict(op="attackMove", actor=e["id"], cell=self.goal)
                        for e in self.own("E1")])
        for turn in range(210):
            if self.state["ended"]:
                break
            orders = []
            units = self.own("E1")
            enemies = self.visible_enemies()
            contacts.update(ids(enemies))
            for u in units:
                actor = u["id"]
                target = min(enemies, key=lambda e: (dist(u["cell"], e["cell"]), e["id"]),
                             default=None)
                d = dist(u["cell"], target["cell"]) if target else float("inf")
                deployed = u["control"]["deployed"]
                if (deployed and d > 28) or (not deployed and d <= 18):
                    orders.append(dict(op="deploy", actor=actor))
                    intended.pop(actor, None)
                    continue
                order = (dict(op="attack", actor=actor, target=target["id"]) if target else
                         dict(op="attackMove", actor=actor, cell=self.goal))
                if intended.get(actor) != order or turn % 6 == 0:
                    intended[actor] = order
                    orders.append(order)
            if orders:
                orders = [o for o, r in zip(orders, self.check(*orders)) if r["allowed"]]
            if turn % 5 == 0:
                self.log(f"{len(units)} infantry, {len(enemies)} enemies in sight")
            self.step(40, *orders, combat=True)
        require(contacts, "No combat contact")
        require(self.state["ended"] and self.state["result"] == "Victory",
                f"No victory at frame {self.state['frame']}: {self.state['result']}")
        self.log(f"Terminal result {self.state['result']}")
        return len(contacts)

    def check_income(self):
        self.wait(lambda: self.state["credits"] > self.expected, interval=60, timeout=2800)
        self.income = self.state["credits"] - self.expected
        self.log(f"Ore delivered for {self.income}")



def audit_fog(call, player):
    """Oracle used only to test privacy. The strategy never uses the result."""
    start = call("player.observe")
    require(not ({"houses", "projectiles", "hash", "score", "eventHash", "revision"} & start.keys()),
            "Debug state in player results")
    raw = call("sim.query")["entities"]
    raw_actor = next(e for e in raw if e["owner"] == start["owner"])
    require(not call("player.observe", dict(actor=raw_actor["id"]))["entities"],
            "Disclosed seat accepts the administrator's entity reference")
    require(not player.check(dict(op="guard", actor=raw_actor["id"]))[0]["allowed"],
            "Player order bypassed seat reference validation")
    enemy = next(e for e in raw
                 if e["type"] == "SMCV" and e["owner"] != start["owner"])
    real = enemy["id"]
    fake = 10**10
    require(not call("player.observe", dict(actor=real))["entities"], "Hidden actor query succeeded")
    x, y = enemy["cell"]
    unseen = call("player.observe", dict(area=[x - 1, y - 1, 3, 3]))
    require(not unseen["cells"] and not unseen["entities"], "Unexplored map information leaked")
    actor = player.own()[0]["id"]
    hidden = dict(op="attack", actor=actor, target=real)
    trial = player.check(hidden, dict(hidden, target=fake), dict(op="guard", actor=real),
                         dict(op="guard", actor=fake), dict(op="move", actor=actor, cell=[0, 0]))
    require([r.get("code") for r in trial] == ["UnavailableTarget"] * 2 +
            ["UnavailableActor"] * 2 + ["OutsideMap"], f"Rejected orders leak state: {trial}")
    for a, b in [(0, 1), (2, 3)]:
        require(trial[a]["reason"] == trial[b]["reason"], "Hidden and unknown IDs differ")
    bad = call("player.step", dict(orders=[dict(op="deploy", actor=actor), hidden]))
    require(not bad["ok"] and not bad["submitted"] and bad["advanced"] == 0,
            "Invalid batch partially executed")
    call("player.observe", dict(area=[0, 0, 65, 65]), reject=True)
    call("player.step", dict(orders=[hidden] * 33), reject=True)
    call("player.open", dict(SETUP, battle={"country": "unknown"}), reject=True)
    require(call("player.observe") == start, "Checks or invalid requests changed state")
    player.log("Fog, hidden IDs, invalid batches and bounds verified")


def audit_mask_and_credit(call, verbose):
    """An ordinary visible cell must not disclose a camouflaged vehicle."""
    setup = dict(SETUP, map="project/Visibility.map", battle=dict(SETUP["battle"], credits=0))
    player = Pilot(call, verbose)
    player.state = player.request("open", **setup)
    player.step(3)
    hidden, = call("sim.query", dict(type="MGTK"))["entities"]
    area = player.request("observe", area=[*hidden["cell"], 1, 1])
    require(area["cells"][0]["visible"] and not area["entities"], "Disguise exposed")
    order = dict(op="command", plugin="user.main", name="pulse", target=hidden["id"])
    require(player.check(order)[0].get("code") == "UnavailableTarget",
            "Module packet exposed disguised ID")
    player.deploy()
    power = dict(op="produce", type="GAPOWR")
    check, = player.check(power)
    require(check["allowed"] and check["advice"]["warning"] == "InsufficientFunds",
            "The sidebar accepts an order before its first paid step")
    player.step(100, power)
    require(player.state["credits"] == 0 and not player.state["queue"][0]["readyToPlace"],
            "Unfunded building completed")
    player.log("Disguise mask and unpaid production verified")


def audit_actions(call, out, verbose):
    """Map fixtures isolate special orders from the unmodified 1v1 game."""
    p = Pilot(call, verbose)
    p.state = p.request("open", **dict(SETUP, map="project/Orders.map"))
    p.step(36)

    def actor(kind, index=0):
        return p.own(kind)[index]["id"]

    def target(kind):
        return next(e["id"] for e in p.state["entities"] if e["type"] == kind)

    transport = actor("FV")
    infantry = ids(p.own("E1"))
    # Observation order follows disclosure, not factory seniority.
    candidates = [e for e in p.own("GAPILE")
                  if e["building"]["canSetPrimary"] and not e["building"]["primary"]]
    require(len(candidates) == 1, f"Expected one alternate factory: {p.own('GAPILE')}")
    barracks = candidates[0]["id"]
    oil = target("CAOILD")
    house = target("CACHIG03")
    damaged = p.own("GAPOWR")[0]
    power = dict(op="super", type="AmericanParaDropSpecial", cell=[42, 49])
    require([r.get("code") for r in p.check(power, dict(op="cancelSuper"),
            dict(op="unload", actor=transport), dict(op="undeploy", actor=damaged["id"]))] ==
            ["NotReady", "NoSelection", "EmptyHold", "CannotUndeploy"],
            "Action preflight did not reject an unavailable action")
    p.step(125, dict(op="enter", actor=infantry[0], target=transport),
           dict(op="repair", actor=damaged["id"]),
           dict(op="capture", actor=actor("ENGINEER"), target=oil),
           dict(op="garrison", actor=infantry[1], target=house),
           dict(op="primary", actor=barracks),
           dict(op="sabotage", actor=actor("GHOST"), target=target("NAHAND")),
           dict(op="deploy", actor=actor("AMCV")))
    repaired = p.own("GAPOWR")[0]
    require(repaired["health"] > damaged["health"] and repaired["building"]["repairing"],
            "Damaged plant did not repair")
    require([e["id"] for e in p.own("GAPILE") if e["building"]["primary"]] == [barracks],
            "Primary factory did not switch")
    require(actor("CAOILD") == oil, "Engineer did not capture the oil derrick")
    require(p.own("FV")[0]["control"]["passengers"] == 1 and
            p.own("CACHIG03")[0]["control"]["occupants"] == 1, "Boarding failed")
    require(not p.own("E1"), "Passengers still shown as independently controllable")
    require(all(p.check(dict(op="stop", actor=n))[0]["code"] == "UnavailableActor"
                for n in infantry), "Hidden passenger accepted independent orders")
    p.step(160, dict(op="unload", actor=transport), dict(op="unload", actor=house),
           dict(op="sell", actor=damaged["id"]), dict(op="undeploy", actor=actor("GACNST")))
    require(set(infantry) <= set(ids(p.own("E1"))), "Failed to disembark the transported infantry")
    require(not p.own("GAPOWR") and p.own("AMCV") and not p.own("GACNST"),
            "Sale or construction yard repack failed")
    require(not call("sim.query", dict(type="NAHAND"))["entities"], "C4 target still active")
    p.log("Repair, primary factory, sale, transport, occupation, capture, C4 and repack verified")
    for order in [dict(op="move", actor=transport, cell=[47, 49]),
                  dict(op="stop", actor=transport), dict(op="guard", actor=transport),
                  dict(op="scatter", actor=transport),
                  dict(op="forceFire", actor=infantry[0], cell=[42, 47])]:
        p.step(30, order)

    p.step(6000)
    require(p.check(power)[0]["allowed"], "Airborne support never charged")
    before = len(p.own("E1"))
    p.step(400, power)
    require(len(p.own("E1")) > before and not p.check(power)[0]["allowed"],
            "Paratroopers did not land or cooldown was bypassed")
    source = p.own("AMCV")[0]["cell"]
    follow = dict(op="super", type="ChronoWarpSpecial", cell=[31, 50])
    require(not p.check(follow)[0]["allowed"], "Chrono destination accepted without source")
    p.step(3, dict(op="super", type="ChronoSphereSpecial", cell=source))
    require(p.state["nextSuper"] == follow["type"] and p.state["after"] is None,
            "Chrono destination and pagination must be independent")
    p.step(240, follow)
    require(p.own("AMCV")[0]["cell"] == follow["cell"] and p.state["nextSuper"] is None,
            "Chronosphere did not move the MCV")
    p.log("Air drop, cooldown and two-click Chronosphere verified")
    p.step(500, dict(op="surrender"))
    require(p.state["result"] == "Defeat" and p.state["ended"], "Surrender did not end match")
    require(not p.visible_enemies() and not p.request("observe", area=[70, 45, 8, 8])["cells"],
            "Spectator vision exposed on defeat")
    digest = audit_replay(call, out)
    p.log("Surrender and secondary replay verified")
    return dict(frame=p.state["frame"], result=p.state["result"], stateHash=digest)


def replay_view(state):
    """Compare complete responses up to a bijection of viewer-local handles."""
    # A replay drives simulation inputs without the original observation calls.
    # The first exposure of an object can therefore happen on another frame.
    require(state["after"] is None, "Cannot compare a partial replay observation")
    rows = {}
    for row in state["entities"]:
        ident = row["id"]
        require(ident > 0 and ident not in rows, "Invalid or duplicate player handle")
        rows[ident] = (dict(row, id=None), [])
    for group, members in enumerate(state["groups"]):
        for slot, ident in enumerate(members):
            require(ident in rows, "Control group points outside the visible roster")
            rows[ident][1].append(("group", group, slot))
    view = state.get("view")
    if view is not None:
        view = view.copy()
        for name, ident in sorted(view.items()):
            suffix = name.partition(":")[2]
            if name in ("@headlight", "@follow", "@controlled") or suffix == "hero" or suffix.startswith("@"):
                if ident:
                    require(ident in rows, "HUD points outside the visible roster")
                    rows[ident][1].append(("view", name))
                    view[name] = "attached"
    # Include every object field and the exact position of each reference.
    # Two identical units in one cell still occupy separate rows.
    entities = sorted(json.dumps(row, sort_keys=True) for row in rows.values())
    return dict(state, entities=entities, groups=list(map(len, state["groups"])), view=view)


def audit_replay(call, out):
    before = call("player.observe")
    record = call("sim.record")
    require(record["setup"]["battle"] == SETUP["battle"], "Lost battle options")
    reply = call("sim.replay", dict(record=record))
    require(reply["verified"], "Authoritative replay mismatch")
    require(replay_view(before) == replay_view(call("player.observe")), "Player replay mismatch")
    if out:
        out.write_text(json.dumps(record, ensure_ascii=False, indent=2), encoding="utf-8")
    return record["expected"]["stateHash"]


def demonstrate(studio, data, project, *, artifacts=None, quick=False, verbose=False):
    original = hashes(project)
    with connect(studio, data, project) as call:
        schema = call("player.describe")
        require(len(schema["orders"]) >= 30, "Missing player verbs")
        audit_mask_and_credit(call, verbose)
        secondary = None
        if not quick:
            secondary = audit_actions(call, artifacts and artifacts / "orders.record.json", verbose)
        player = Pilot(call, verbose)
        player.start()
        audit_fog(call, player)
        player.deploy()
        paused = call("player.observe")
        call("sim.checkpoint", dict(name="yard"))
        player.queue_test()
        call("sim.restore", dict(name="yard"))
        player.state = call("player.observe")
        require(player.state == paused, "Player state changed on rollback")
        energy = player.state["view"]
        player.step(3, dict(op="command", plugin="user.main", name="pulse"))
        require(energy != player.state["view"], "Ability did not spend energy")
        count = 2 if quick else 18
        player.economy(count)
        player.force(count)
        contacts = 0 if quick else player.fight()
        player.check_income()
        state_hash = audit_replay(call, artifacts and artifacts / "practice.record.json")
        require(hashes(project) == original, "Test changed the input project")
        return dict(verified=True, frame=player.state["frame"], result=player.state["result"],
                    contacts=contacts, steps=player.steps, orders=player.orders,
                    stale=player.stale, oreIncome=player.income,
                    stateHash=state_hash, credits=player.state["credits"], controls=secondary)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--studio", type=Path, required=True)
    parser.add_argument("--data", type=Path, required=True)
    parser.add_argument("--artifacts", type=Path, help="New folder for project, records and report")
    parser.add_argument("--quick", action="store_true", help="Stop after training two troops")
    parser.add_argument("--verbose", action="store_true")
    args = parser.parse_args()
    studio, data = args.studio.resolve(), args.data.resolve()
    def run(root, keep):
        project = root / "Mods" / "Practice"
        setup_project(studio, data, project)
        report = demonstrate(studio, data, project, artifacts=root if keep else None,
                             quick=args.quick, verbose=args.verbose)
        if keep:
            (root / "report.json").write_text(json.dumps(report, indent=2), encoding="utf-8")
        print(json.dumps(report))

    if args.artifacts:
        target = args.artifacts.resolve()
        target.mkdir(parents=True, exist_ok=False)
        run(target, True)
    else:
        with tempfile.TemporaryDirectory(prefix="oreo-player-") as temp:
            run(Path(temp), False)


if __name__ == "__main__":
    main()

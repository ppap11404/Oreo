"""Check UI -> input -> lockstep in the two hidden Windows probe clients.

The clients receive different HUDs. They agree on the command definition,
charge two points and report the sender, argument and execution frame.
"""

import ctypes
import json
import re
import time
from ctypes import wintypes as wt

BUTTON = (32, 145, 174, 54)
ROUNDS = 3
RECORD = re.compile(r"HUD_OK (\d+) (\d+) (\d+) (\d+) (\d+) (\d+)")

LOGIC = """
local casts={}
Commands.register("ping",{min=11,max=22,cooldown=3},function(e)
    assert(e.arg==11 or e.arg==22)
    local before=Resources.get(e.sender,"power")
    local ref=assert(actors[e.sender])
    local old=Entity.get(ref,"LabCounter").shots
    assert(Ability.cast(ref,"Input"))
    assert(Entity.get(ref,"LabCounter").shots==old+1)
    local after=Resources.get(e.sender,"power")
    casts[e.sender]=(casts[e.sender] or 0)+1
    Plugin.log("HUD_OK "..e.sender.." "..e.arg.." "..e.frame.." "..casts[e.sender].." "..before.." "..after)
end)
"""


def geometry(side):
    x, y, width, height = BUTTON
    return x + side * 304, y, width, height


def install(lab, side):
    with (lab / "logic.lua").open("a", encoding="utf8", newline="\n") as f:
        f.write(LOGIC)
    path = lab / "ui.json"
    nodes = json.loads(path.read_bytes())
    x, y, w, h = geometry(side)
    nodes.append(dict(kind="button", id="ping", anchor="top-left", text="Send command",
                      x=x, y=y, w=w, h=h))
    path.write_text(json.dumps(nodes), encoding="utf8")
    with (lab / "ui.lua").open("a", encoding="utf8", newline="\n") as f:
        f.write(f'\nUI.on("ping",function() return UI.send("ping",{11*(side+1)}) end)\n')


def center(side, width, height):
    # Stock sidebar (168) and command strip (32). Match gameplay.rs::locate.
    scale = max(780, min(1500, (width - 168)*1000//1096, (height - 32)*1000//720))
    x, y, w, h = (n*scale//1000 for n in geometry(side))
    point = x + w//2, y + h//2
    if not (0 < point[0] < width-168 and 0 < point[1] < height-32):
        raise ValueError("test window is too small for the HUD")
    return point


def send(procs):
    """Only post to this run's own client windows. Never move the desktop mouse."""
    user = ctypes.windll.user32
    user.GetWindowThreadProcessId.argtypes = (wt.HWND, ctypes.POINTER(wt.DWORD))
    user.PostMessageW.argtypes = (wt.HWND, wt.UINT, wt.WPARAM, wt.LPARAM)

    def owned(proc, hwnd):
        pid = wt.DWORD()
        user.GetWindowThreadProcessId(hwnd, ctypes.byref(pid))
        return pid.value == proc.pid and proc.poll() is None

    def window(proc):
        matches = []

        @ctypes.WINFUNCTYPE(wt.BOOL, wt.HWND, wt.LPARAM)
        def collect(hwnd, _):
            if owned(proc, hwnd):
                title = ctypes.create_unicode_buffer(256)
                user.GetWindowTextW(wt.HWND(hwnd), title, len(title))
                if any(v in title.value.lower() for v in ("vera", "oreo")):
                    matches.append(hwnd)
            return 1

        user.EnumWindows(collect, 0)
        if len(matches) != 1:
            raise ValueError("expected one game window per HUD probe")
        return matches[0]

    windows = [window(proc) for proc in procs]
    for _ in range(ROUNDS):
        for i, (proc, hwnd) in enumerate(zip(procs, windows)):
            rect = wt.RECT()
            if not user.GetClientRect(wt.HWND(hwnd), ctypes.byref(rect)):
                raise ctypes.WinError()
            x, y = center(i, rect.right, rect.bottom)
            for msg, state in ((0x200, 0), (0x201, 1), (0x202, 0)):
                if not owned(proc, hwnd):
                    raise ValueError("HUD test client no longer owns its window")
                if not user.PostMessageW(hwnd, msg, state, x | (y << 16)):
                    raise ctypes.WinError()
                time.sleep(0.05)
        time.sleep(0.46)


def summarize(logs):
    """Matching empty logs are a failure, as is a missing player or a duplicate."""
    a, b = [[[int(v) for v in row] for row in RECORD.findall(log)] for log in logs]
    passed = a == b and len(a) == 2*ROUNDS and len({row[0] for row in a}) == 2
    for arg in (11, 22):
        rows = [row for row in a if row[1] == arg]
        passed &= len({row[0] for row in rows}) == 1
        passed &= [row[3] for row in rows] == list(range(1, ROUNDS+1))
        passed &= all(prev[2] + 3 <= cur[2] for prev, cur in zip(rows, rows[1:]))
        passed &= all(row[4] - row[5] == 2 and row[5] >= 0 for row in rows)
    report = {"ok": passed, "matches": a == b,
              "fields": ["sender", "arg", "frame", "count", "before", "after"], "records": a}
    if a != b:
        report["guest"] = b
    return report

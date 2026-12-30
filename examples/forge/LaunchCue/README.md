# 超武发射后的目标格提示

这是可放入现有 Mod 的示例插件。在**隔离副本**的 `Plugins/LaunchCue/` 放入同目录的 `plugin.toml`、`game.json` 和 `logic.lua`。保留原来的规则与地图，检查没有同名目录或插件 ID。用带可用超武的地图试玩。单独打开此目录不能运行对局。

- `cue.weapon` 填项目的超武类型名。未找到时记录 `unknown_weapon` 并跳过。示例监听所有阵营的该类型发射，适合全视野测试。用于对战前检查雾区、阵营信息和旁观权限。
- `cue.timeline` 选择同一数据文件中的时间轴。默认在成功发射后第 3、11、19 个模拟帧对目标格请求三种大小的闪光。把三项 `at` 改成 8、16、24 可验证延迟，保持它们不超过 `duration`。
- 查工坊记录中的 `launch_X_Y` 和 `cue_偏移`。状态 0 代表动作已接受，还要看实际画面。取消选点和发射其他类型时不应有这些标记。注意日志有长度限制。
- 与相同种子、相同输入的对照比较发射次数、受击记录和视效。相同内容和输入再跑一遍检查可重复性。装入模拟插件可能影响状态摘要，联机双方要加载一致的内容。

发射通知没有逐次命中、施法单位或桥面高度。这个示例只请求闪光，不重新发射、不指定新的伤害源，也不替换已有的原生表现。参见[工坊开发流程](../../../docs/zh-CN/forge-first.md)。

## 在工坊内预演

可以把 `idle.json` 作为新增场景传给工坊。它使用工坊自带的 `sample/breakwater.map`，检查没有施放时没有活动的时间轴，也没有定时器被拒绝。建议在只含本例的隔离工程执行，其他插件也可能有活动时间轴。使用以下片段前需要按[工坊进程接口](../../../docs/zh-CN/forge.md#进程接口)提供 `call(method, params)` 函数，返回成功响应中的 `result`。运行时从样例文件夹读取 JSON。

```python
from pathlib import Path
import json

base = call("project.index", {})["revision"]
edits = [
    dict(op="set", target="sample.launchcue/timelines/Pulse",
         path=f"/keys/{i}/at", expected=at, value=at+5)
    for i, at in enumerate([3, 11, 19])
]
edits.append(dict(op="scenario", name="launchIdle",
                  scenario=json.loads(Path("idle.json").read_bytes())))
proposal = dict(base=base, edits=edits)
plan = call("project.plan", proposal)
report = call("project.verify", proposal)
assert report["ok"] and report["verified"] and not report["saved"]
assert report["candidate"] == plan["candidate"]
```

场景名需未被使用。预演不会写回项目。这个无头检查没有覆盖真实点击或可见闪光，仍应按上面的步骤实测。

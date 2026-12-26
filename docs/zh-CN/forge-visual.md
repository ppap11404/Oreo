# 工坊视觉检查

用 `trial.run` 捕获一场可重放的单机对局，再用 `visual.inspect` 定位像素。批量修改前后可用 `visual.compare` 检查同一张地图、同一种子和同一帧。`visual.asset` 可单独检查工程素材。

工坊会记录截图宽高与 SHA-256。读取时会对照报告校验对应图层和清单，避免将文件损坏误判成画面变化。普通截图旁多出的诊断清单、缺少清单的诊断帧和没有摘要的旧截图不能用作对照，请重新采集。

## 一次完整检查

`OreoStudio.exe` 和 `Oreo.exe` 需要来自同一批构建。以下 PowerShell 示例使用 `EngineLab` 示例工程。目录按本机安装位置调整。

```powershell
$OutputEncoding = [Text.UTF8Encoding]::new($false)
[Console]::OutputEncoding = $OutputEncoding
$studio = (Resolve-Path .\OreoStudio.exe).Path
$game = (Resolve-Path .\Oreo.exe).Path
$project = (Resolve-Path .\Mods\EngineLab).Path

function Invoke-OreoVisualRpc($method, $params) {
    $request = @{jsonrpc="2.0";id=1;method=$method;params=$params}
    $response = $request | ConvertTo-Json -Depth 64 -Compress |
        & $studio --mod $project --game $game --rpc - |
        ConvertFrom-Json
    if ($response.error) { throw $response.error.message }
    return $response.result
}

$scene = Get-Content -LiteralPath "$project\Scenarios\arc.json" -Raw -Encoding UTF8 | ConvertFrom-Json
$scene | Add-Member -NotePropertyName visual -NotePropertyValue $true -Force
$scene.captures = @(10, 28)
$run = Invoke-OreoVisualRpc "trial.run" @{scenario=$scene}
$shot = ($run.captures | Where-Object frame -eq 28).visual
if (-not $shot) { throw "缺少第 28 帧诊断" }
$shot.layers

# 使用交叠统计中的实际像素，避开透明边角。
$pair = $shot.overlaps.pairs | Select-Object -First 1
if ($pair) {
    $point = @(
        ($shot.geometry.origin[0] + $pair.composition[0]),
        ($shot.geometry.origin[1] + $pair.composition[1])
    )
    $pick = Invoke-OreoVisualRpc "visual.inspect" @{trial=$shot.trial;frame=28;point=$point}
    $pick.pixel | ConvertTo-Json -Depth 10
    $cut = Invoke-OreoVisualRpc "visual.inspect" @{trial=$shot.trial;frame=28;entity=$pair.front}
    $cut.preview
}
$diff = Invoke-OreoVisualRpc "visual.compare" @{
    trial=$shot.trial;frame=10;other=$shot.trial;otherFrame=28;layer="world";tolerance=2
}
$diff | ConvertTo-Json
```

也可以由常驻服务逐行接收 JSON-RPC。`visual.describe` 返回图层、支持的文件和参数约定。`trial.run` 的 `scenario` 是完整场景对象，场景帧从 1 开始计数。打开 `visual` 时指定 1 到 4 个互不重复的 `captures`。正常运行、联机和普通截图均不触发额外渲染。工坊为隐藏试玩写入静音配置，仅在目录、启动参数和单机对局检查通过后启用采集。

## 查看像素与裁剪

```json
{"jsonrpc":"2.0","id":2,"method":"visual.inspect","params":{"trial":"Trial-ABCD","frame":28,"point":[510,323],"layer":"surface","rect":[450,270,150,120]}}
```

- `trial` 使用上一次运行的 `captures[i].visual.trial`。只能给出 `StudioOutput` 下的一级 `Trial-…` 名字。`frame` 对应报告中已完成截图的帧。
- `point=[x,y]` 始终按最终截图坐标取样，左上角为零。返回同一位置的各个图层、战场范围标志、对象、界面绘制和交互矩形。黑边位置只返回最终颜色和 `outsideComposition`。
- `geometry.origin` 是最终截图中合成画面的左上角。先减去它，再映射到指定图层。对较小的光晕图按像素中心读取最近纹素，`texel` 给出实际读取的位置。游戏合成时会过滤相邻纹素。
- `rect=[x,y,w,h]` 使用所选图层自身的像素坐标，右边和下边不包含在内。`final`、`uiBounds` 使用最终截图大小。`uiDelta` 使用合成画面大小。局部裁剪不会改变 `point` 的坐标系。
- `entity` 使用该帧的 `objects.index`，从 1 开始。透明区域按对象掩码剔除。未给 `rect` 时自动裁到覆盖边界。`bodies` 和 `shadows` 分别按主体、阴影掩码裁剪。只支持全尺寸图层。
- `display` 是本场景中 Display 所有者的 64 位编号，以字符串保留精度。`index` 仅在当前帧有效。`owners` 在 RPC 摘要中有数量限制，全表见 `manifest`。`coverage`、`bodyCoverage` 和 `shadow` 给出相应图层的像素数和合成画面边界。
- `overlaps.pairs` 给出前景与主体属于不同对象的像素数和样本坐标。记录至多 1024 组，返回其中覆盖最多的 128 组。`truncated` 会指出截断。重放沿用最终战场深度，已写入深度并完全挡住后方的物体可能没有下层样本。这里的归属用于渲染诊断，游戏的选中、伤害和鼠标命中仍由各自逻辑判断。

## 如何解释图层

| 图层 | 来源与意义 |
| --- | --- |
| `ground` | GPU 合成画面。地形、贴花和地面内容已绘制，静态树、当前建筑和对象尚未绘制。 |
| `base` | GPU 合成画面。保留的 Display 对象已画完，后面的调试标记、战争迷雾和后期尚未全部合成。 |
| `lit` | GPU 合成画面。已进行战场滤镜、炫光和天气处理，战场抗锯齿与后置界面尚未绘制。 |
| `world` | GPU 战场画面，位于屏幕固定 UI 之前。 |
| `final` | 最终屏幕截图，包含 HUD、侧边栏和光标。普通场景截图也可查此层。 |
| `depth` | 直接回读战场 `Depth32Float`，还原原生 16 位 Z。越小越近，清空值 65535。Z 代表绘制深度，不能直接用作离地高度。 |
| `objects` | 使用同一批精灵、实例缓冲、投影和图集，以真实战场 Z 只读重放 GPU 覆盖。包含动态动画。 |
| `bodies` | 同一方式仅重放单位、建筑和场景地物。与 `objects` 一起区分爆炸和下面的单位。 |
| `shadows` | 单独重放对象阴影的覆盖范围。原生目标像素编辑、同深度竞争、半透明多层混合和负 Z 特殊处理均可能影响最终颜色。线条、光晕、状态字和 UI 不参与精灵归属。 |
| `surface` | VXL/GLB 可见表面。正在受光时读实际表面缓冲，未启用该通道时使用同一投影管线单独重放。`code=0` 表示没有该表面，`1..225` 解码为相机空间法线，`255` 表示不受光材质。`liftEstimate` 为投影高度估值。 |
| `receiver` | 用当前建筑网格和共享材质查找函数投影得到的接收面。法线已经量化，`heightBand` 表示约 4 单位宽度的高度区间。模型覆盖时仍可能查到下方建筑的接收面。 |
| `water` | 有水面通道时读当前地形材质缓冲。否则在可用时按实际地块、深度、雾和材质做独立重放。区分陆地、隐藏区域、岸边、水面和掩码外部。水面材质表达地形，不包含之后画上去的单位。 |
| `emission`、`glow`、`spill` | 实际炫光管线的线性发光、紧凑光晕和宽范围扩散输入。前两项为半分辨率，最后一项为八分之一分辨率，尺寸向上取整。 |
| `beam` | GPU 使用当前三维线段网格、接收面法线和距离衰减计算线段入射光，处于材质着色、可见度、全局强度和显示转换之前。可用于确认高处光束是否照到下方建筑。 |
| `lightDelta`、`uiDelta` | 从 `base` 与 `lit`、`world` 与 `final` 的 RGB 绝对差推导。会包含两次取样之间的所有变化。 |
| `uiBounds` | 在最终截图上叠加工坊 HUD 的布局边界。青色表示有效交互，红色表示禁用，黄色表示文字，紫色表示图像，绿色表示填充，白色表示战场范围。文字矩形包括留白。原生侧边栏不提供控件级边界。 |

原生 PNG 保留数据通道。`depth` 是灰度 16 位。三张归属图分别用 RGB 的低、中、高字节存储 24 位索引，零表示没有归属。发光类缓冲使用 16 位 RGBA 保存半精度浮点位型。`visual.inspect` 给出可直接查看的 `preview` 并返回数值。`native.source` 区分直接读回、着色器采样和独立重放。`missing` 会列出当前没有生成的可选缓冲。`lightSources` 统计图元数量，其中 `occluders` 是遮光提交，`spatialSegments` 是三维发光线段，`haloSegments` 是只有屏幕光晕的线段，多段可能属于同一次攻击。

## 回归与素材检查

`visual.compare` 的 `trial`、`other` 指向两次试验，`otherFrame` 默认等于 `frame`。`layer` 默认 `final`。同尺寸、同格式的图层可用相同的 `rect` 比较。零容差包含任何原始数值差异。正 `tolerance` 使用 8 位预览通道阈值，深度图共享显示范围。`rawChanged` 单列原始数值有差异的像素数，`bounds` 是超过容差的范围。检查归属时还需核对每帧所有者表，因为不同帧的索引可能重新分配。

```json
{"jsonrpc":"2.0","id":3,"method":"visual.asset","params":{"file":"ground.dds","seam":true}}
{"jsonrpc":"2.0","id":4,"method":"visual.asset","params":{"file":"turret.shp","palette":"unittem.pal","frame":4}}
```

素材必须已在当前工程数据或布局中声明。仅接受文件名，不解析任意目录、重解析点和网络地址。素材 `frame` 从零开始。`metrics` 包括覆盖范围、边界接触、透明区隐藏颜色、半透明像素数和可见平均颜色。`seam=true` 增加 2×2 拼接预览，比较相对边缘与相邻纹素的预乘 RGBA 平均差值。高差异可用于定位接缝，仍需结合游戏实际比例复核。

- PNG/APNG、WebP、DDS、PCX 使用引擎解码。DDS 取单张二维纹理的最高分辨率级别。
- SHP 还原帧偏移和透明索引，并统计被画布裁掉的像素、空帧和 16 至 31 号索引。TMP 选择一个子块，包含额外绘制面。PAL 可单独检查 256 色。SHP 和 TMP 未指定色板时用灰度显示索引。
- VXL 按节检查边界、法线索引和体素数。若同时声明同名 HVA 则使用其变换。单查 HVA 需同名 VXL。GLB 默认显示静止姿态，指定 `frame` 后使用首段动画。四方向图按统一比例做 CPU 几何投影，便于查找部件偏移和缺面。实际材质、灯光、混合和遮挡请使用场景捕获。

## 文件与容量

试玩使用私有临时目录。工坊核对图层清单、PNG 规格和 SHA-256 后，才随该次报告保存在 `StudioOutput/Trial-…`。检查失败会放弃临时目录。诊断单帧最多 4,194,304 像素，单边最多 8192，单图最多 20 MiB。一次试验的额外图层及清单最多 128 MiB。素材预览位于 `StudioOutput/Visual`。裁剪和差异预览与对应报告放在一起。相同内容复用文件，每个目录最多 128 个、共 256 MiB 的生成预览，超出预算会提示清理。保留需要的报告后可按试验目录整体移除。

图形诊断会同步读取 GPU，适合少量关键帧。性能测量请关闭 `visual`，避免把回读、重放和 PNG 编码计入正常渲染开销。

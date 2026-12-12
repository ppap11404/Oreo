---
name: oreo-building-texture
description: 把红警 2 / 尤里的复仇建筑 SHP 或透明合成图与正面、东向、西向三张深度图烘焙为 Oreo 可读取的 ORD v1 数据纹理 PNG。用于导出或更新单栋建筑、从 BuildingDepth.zip 恢复素材、检查建筑编号及锚点、排查高光和投影错位。支持天气控制器 GAWETH → GAWEAT 的五球法线校准。
---

# 从建筑素材和三向深度图导出 Oreo 数据纹理

每个建筑类型交付一张 `<Rules ID>.png`。Oreo 继续用原 SHP 绘制颜色，用 PNG 里的**表面法线、材质、离地高度**计算受光，用**俯视遮挡高度范围**计算投影。太阳方向、爆炸位置和强度由运行时提供，同一份数据可用于不同地图和建筑实例。

## 直接使用

在 Oreo 仓库根目录打开 PowerShell。Python 3.10+、NumPy 和 Pillow 即可处理已有的三向深度图。使用仓库自带的 [建筑索引包](../../../RenderAssets/BuildingDepth.zip) 验证导出，无需游戏素材、GPU、模型或 Blender。

> $oreo-building-texture 从 RenderAssets/BuildingDepth.zip 导出天气控制器 GAWEAT，放到临时目录并校验锚点和五球材质，保留游戏现有素材。

```powershell
$tool = 'tools\shp_depth\export_texture.py'
$work = Join-Path ([IO.Path]::GetTempPath()) 'oreo-building-texture'
$out = Join-Path $work 'pack'
python -B $tool RenderAssets\BuildingDepth.zip --building GAWEAT --out $out
if ($LASTEXITCODE -ne 0) { throw '导出失败，检查输入与报错' }
python -B $tool (Join-Path $out 'GAWEAT.png')
```

第一条 Python 命令导出单栋建筑。第二条只读回成品，打印 JSON。脚本先在临时目录校验，成功才替换输出目录中的同名文件。查看全部参数可运行 `python -B $tool --help`。

**从原始 SHP 和三向深度图开始**时，在下面指定本地素材库及 [上游工作流](../../../tools/shp_depth/README.md) 的输出目录。读加密 MIX 需要 PyCryptodome 或可用的 OpenSSL Blowfish 接口。

```powershell
$inputDir = 'results\gaweth-shp-depth'
$assets = 'vera20k-game-data'
python -B $tool $inputDir --source-id GAWETH --building GAWEAT --out (Join-Path $work 'full') --recipe tools\shp_depth\weather.json --assets $assets --weather-spheres
```

已有 `*-source.png` 时可省略 `--recipe` 和 `--assets`。提供配方时，脚本会合成图层并与已有参考图逐像素比对。

## 准备一栋新建筑

1. 查生效的 Rules 节和 ART 映射。`--building` 填游戏建筑编号，`--source-id` 填目录中文件前缀，默认取 `depth.json` 的 `id`。天气控制器的前缀为 `GAWETH`，游戏编号为 `GAWEAT`。只用后者给成品命名。
2. 固定剧场、调色板、建筑状态、主体帧和叠加层。保留原始画布、透明孔洞和偏移，剔除地面、原版投影、充能电弧等临时特效。形状变化明显的开合或损坏状态要分别生成和验证，单个同名 PNG 只能表示所选几何。
3. 选择一种来源。已有 `*-source.png` 时可直接使用。需要从 SHP 合成时复制 [天气控制器配方](../../../tools/shp_depth/weather.json)，修改 `id`、`palette`、`canvas` 和 `layers`。主体放在第一层，后续按绘制顺序填写 `source`、从 0 开始的 `frame` 和可选的 `offset: [dx, dy]`。资源路径相对 `--assets`，嵌套 MIX 用 `::` 分隔。若同时提供合成图和配方，脚本会比对 RGBA 像素。
4. 确认正面和东西侧来自同一份几何、标尺和地平面。缺少投影参数时，先找回原始 `depth.json`。若要连同深度图重新生成，可用工作区 `python -B tools\shp_depth\run.py --recipe <配方> --assets <素材库> --output <新目录>`，见该目录的 `README.md`。这一步依赖本地模型环境和 Blender。

### 输入目录

下表的 `ID` 代表文件前缀。单张彩色深度预览图无法恢复原始采样值和投影坐标。

| 文件 | 要求和用途 |
|---|---|
| `ID-source.png` 或 `--recipe` | 原始图层合成的 RGBA8，Alpha 大于 0 表示建筑可见。画布和正面图逐像素对应。 |
| `ID-front.png` | 游戏相机视角的线性灰度 16 位 PNG，决定表面朝向与离地高度。 |
| `ID-east.png`、`ID-west.png` | 两张线性灰度 16 位 PNG，共用“南北位置 × 高度”网格。允许尺寸与正面不同。保持相同的行列方向，不要翻转西图。 |
| `depth.json` | 保留上游完整元数据，包括 `source`、`projection.front`、`projection.side`、`ground_z_estimate` 和相机及世界基向量。保留并核实已有的 SHA-256。 |
| `ID-front-mask.png` | 推荐保留灰度 8 位置信图。0 透明，64 未知，128 外推，255 直接命中。缺失时脚本把非零深度当作直接命中，无法区分外推像素，交付时注明。 |
| `ID-normal.png`、`ID-material.png` | 可选的一对表面图，分别为 RGBA8 法线和 L8 材质。法线 Alpha 覆盖须与建筑吻合。材质值 0 普通、85 金属、170 球面。缺一张会自动重算两张。 |

如果出现 `Checksum mismatch`，先确认深度图和元数据来自同一版导出。主动更新了深度图时，用上游流程同步更新 `depth.json`，并检查投影参数是否随几何变动。不要通过删除校验值掩盖错配。

## 选择导出方式

**完整 SHP 画布**使用 `source.rect`，多层配方使用第一层的 `rect` 加 `paste` 定位主体。下面的通用建筑示例自动读取前缀。更换正面深度或颜色后加 `--rebuild-surface` 重算法线和材质。若已有人工精修的成对表面图，去掉该参数以保留精修。

```powershell
$dir = 'results\oreo-other-building-depth\depth\AMMOCRAT'
python -B $tool $dir --building AMMOCRAT --out (Join-Path $work 'new') --rebuild-surface
```

`--weather-spheres` 会重建表面，并按原版 154 × 154 画布校准一个大球和四个小球的可见区域。该选项仅适合这个版本的天气控制器。球心、半径和遮挡多边形在 [depth_inputs.py](../../../tools/shp_depth/depth_inputs.py) 的 `SPHERES` 中。替换了造型或位置时应重新标定。

**已有索引包**时优先读取 `index.json` 中的对齐方式、法线和材质。ZIP 默认按 `--building` 查索引键，键名不同时另给 `--source-id`。只需导出一栋，无需解压整包。

**从游戏画面裁下的建筑**需要地图锚点。用同一帧、同一像素尺度下的“裁切框左上角减建筑地图锚点”计算 `--anchor X Y`，向右、向下为正。优先读取索引的 `alignment.map_anchor_offset_px`。缺少定位信息时停止导出并说明缺什么，避免用裁切框中心猜测。下面的 `-56 -17` 只适用于这一份裁图。

```powershell
$crop = 'results\oreo-allied-lighting\depth\GAWEAT'
python -B $tool $crop --building GAWEAT --anchor -56 -17 --out (Join-Path $work 'crop')
```

## 从三张图到一张 PNG

1. **解码深度。** 0 表示无数据，有效值先算 `d = (code - 1) / 65534`。正面用 `D = lo + d × (hi - lo)` 还原相机方向深度。东西图分别用 `xE = xmin + dE × span`、`xW = xmax - dW × span`，其中 `span = xmax - xmin`。两图有效区应一致，在有效区以 32 位整数检查 `east + west >= 65536`，确保 `xW <= xE`。
2. **生成受光表面。** 将正面深度换成像素单位，按 `normalize(-∂D/∂x, +∂D/∂y, 1)` 求法线。避开断层，对外推区保守处理。通过原图亮度和色差估算金属材质，手工材质优先。设 `s = pixels_per_unit`、`g = ground_z_estimate`，30° 相机下像素高度为 `clamp(round((origin_y - row - 0.5) × √0.75 + (0.5 × D - g) × s), 0, 1023)`。这里 D 用模型单位，深度为 0 时取 g。
3. **生成投影数据。** 侧图每隔两个像素取样，填充同一行列的 `[xW, xE]` 区间，投到建筑局部的俯视网格。每 2 像素存一组最低和最高遮挡高度。单个区间会合并中间的空洞，桥洞、镂空支架和细杆需要重点检查。
4. **写入 ORD v1。** [bake_live_atlas.py](../../../tools/shp_depth/bake_live_atlas.py) 把头部、裁紧后的表面块和遮挡块上下排列。每个像素的 RGBA 保存四个原始字节。保留透明像素的 RGB 和 Alpha，禁止预乘、调色、缩放、裁边、索引色转换及 sRGB 解码。着色器按 `Rgba8Uint` 和 `textureLoad` 读取。

| 区域 | 字节含义，坐标从 0 开始 |
|---|---|
| 文件头 `x=0, y=0..10` | 每个像素按小端读两组 16 位数 `R+256G`、`B+256A`。有符号坐标写入前加 32768。 |
| 第 0 至 5 行 | 依次为表面偏移、表面块起点、表面宽高、遮挡网格原点、遮挡块起点、遮挡宽高。偏移和网格原点带偏置。 |
| 第 6 至 10 行 | 最高遮挡高度和定位模式（1 原画布，0 裁图）、标识 `(79,82,68,1)`、原画布主体左上角、剔除范围最小点、最大点。后面三项坐标带偏置，裁图忽略第 8 行。 |
| 表面块，从第 11 行开始 | 小端 32 位中，位 0–5、6–11、12–17 存法线 XYZ，各自从 0–255 量化到 0–63。位 18–27 存高度，位 28–31 存材质，0 空、1 普通、2 金属、3 球面。 |
| 下方遮挡块 | RG 为最低高度，BA 为最高高度，都是小端 uint16。最高高度 0 为空格。 |

## 校验和接入 Oreo

先读回输出，核对 `anchor`、`surface_offset`、`body_origin`、`surface_pixels`、`occluder_pixels` 和 `top`。`material_pixels` 依次统计普通、金属、球面。目录输入还检查三图位深和覆盖关系。`negative_thickness` 必须为 0，`front_inside_side_interval_fraction` 明显偏低时复查朝向、标尺和地面。只读成品或 ZIP 导出无法重新验证源 SHP 的对应关系。

| 天气控制器样例 | 成品尺寸 | 表面像素 | 球面像素 | 遮挡格 | 最高值 | 表面偏移 |
|---|---:|---:|---:|---:|---:|---|
| 原 SHP + 五球校准 | 111 × 174 | 7866 | 2482 | 2733 | 81 | `[21, 45]` |
| 当前索引包或指定裁图 | 111 × 171 | 7726 | 2482 | 2699 | 82 | `[-56, -17]` |

上述数值只适用于随示例指定的输入。完整画布和游戏裁图的可见轮廓、侧图采样精度不同。比对现用天气控制器请用索引包或配套裁图。

仅在用户要求安装时，把通过检查的 `<Rules ID>.png` 放进目标 Oreo 实例的 `RenderAssets\BuildingDepth\`。覆盖前将旧文件备份到素材目录外。在同一实例的 `RenderFilters` 下放置并启用 [LiveBuildingLight.wgsl](../../../RenderFilters/LiveBuildingLight.wgsl)，参见 [滤镜用法](../../../docs/zh-CN/reshade-wgsl.md)。更新后重新启动对应实例，无需重新编译。原 SHP 和规则仍由游戏正常加载，三张中间深度图无需随成品部署。

若用户要求实机验证，启动前把测试实例的音效、语音、音乐设为 0。检查日志中的 `Loaded external building geometry <ID>`。遇到 `Unable to load building geometry` 时核对编号、路径和文件头。遇到 `Building geometry atlas full` 时检查图集容量。观察早晚向阳面、背光侧投影以及夜间不同方向的点光源反射，确认建筑挪位后受光与投影仍贴合。

交付时列明素材前缀、Rules ID、目标路径、定位模式、是否重建表面、静态检查结果和实际进行的游戏测试。将缺失置信图、估算材质或未验证的游戏效果一并说明。

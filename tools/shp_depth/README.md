# 从建筑 SHP 生成三向深度图

建筑源数据归档已独立发布。运行 `python -m tools.dev_extras depth` 即可恢复，仅重新烘焙时需要。

[BuildingDepth.zip](../../RenderAssets/BuildingDepth.zip) 收录了 361 个建筑与工事。用包内的 `index.json` 或 `index.csv` 按建筑 ID 找到三向 16 位深度图、法线、材质索引、置信度蒙版和对齐数据。

输入一组已经选好帧号的建筑 SHP 和对应剧场的调色板，输出一张与 SHP 原画布对齐的游戏视角深度图，以及一对可逐像素配对的东西侧深度图。三张图来自同一份本地 TRELLIS.2 推断几何。示例使用 Oreo 素材库中的盟军天气控制器 `GAWETH`。

## P5 外置数据纹理

运行时从 RenderAssets/BuildingDepth/ 读取 361 张独立 PNG，按文件名识别建筑，动态生成 GPU 图集。程序不含建筑数据纹理或内置编号表。普通编译无需源包。重新烘焙需 Python 3.10+、NumPy、Pillow 和单独提供的 `YR-Building-Depth-P5.zip`，该输入的 SHA-256 为 `c497654d44dfddd7ad00c064908b9eea6563c5468f5d0f3b9d3e7fa094241a15`。

```powershell
python -m tools.dev_extras depth
python -B tools/shp_depth/bake_p5.py "$env:USERPROFILE/Downloads/YR-Building-Depth-P5.zip" --dest "$env:TEMP/Oreo-P5"
```

- 读取 P5 主目录 314 项和补充目录 3 项。旧源包提供材质、天气控制器球面校准和另外 44 个编号的完整数据。原工具 `bake_live_atlas.py` 单独运行会导出旧版独立纹理。
- 每个建筑编号使用一个建成待机姿态。按画布偏移和原始主体裁切框定位，取同一像素最大的 Q6 投影地面行。船厂使用配准锚点，保留塔吊和吊钩，不把水花、原影帧或生产动画叠入待机表面。建造、损伤、生产及独立 VXL 挂载不随这张静态纹理切帧。
- 各实体区间分别投到地面网格。ORD v1 每个 2 像素网格仅存最低和最高遮挡高度，同一网格里上下分离的空隙仍是近似值。
- 省略 --dest 时会写入仓库的 RenderAssets/BuildingDepth/。更新发布素材时同步更新 RenderAssets.json 中对应 PNG 的 SHA-256。重启后生效。设置目录的有效文件优先于安装目录，同名文件均缺失或损坏时保留该建筑的原投影。

## 导出 Oreo 建筑数据纹理

用 Python、NumPy、Pillow 从旧版独立索引包导出一张 ORD v1 PNG。以下命令从仓库根目录运行。

```powershell
$out = Join-Path ([IO.Path]::GetTempPath()) 'oreo-building-texture'
python -B tools/shp_depth/export_texture.py RenderAssets/BuildingDepth.zip --building GAWEAT --out $out
python -B tools/shp_depth/export_texture.py (Join-Path $out 'GAWEAT.png')
```

输入也可以是 `run.py` 的输出目录，缺少的法线和材质将从建筑合成图与正面深度推导。`GAWETH` 是天气控制器素材前缀，`GAWEAT` 是命名成品的 Rules ID。

```powershell
python -B tools/shp_depth/export_texture.py results/gaweth-shp-depth --source-id GAWETH --building GAWEAT --weather-spheres --out $out
```

按 [技能文档](../../.agents/skills/oreo-building-texture/SKILL.md) 准备其他建筑或处理裁切锚点。把校验通过的单栋 PNG 放在设置目录下的 `RenderAssets/BuildingDepth/` 并重启，使用 [动态光照滤镜](../../docs/zh-CN/reshade-wgsl.md)。更新单栋素材无需重建图集或编译游戏。

## 运行天气控制器示例

在 Oreo 仓库根目录的 PowerShell 中运行。首次运行使用 WSL 的 GPU 环境，后续运行复用几何缓存。

```powershell
python tools/shp_depth/run.py
```

输出在 `results/gaweth-shp-depth/`。可以单独准备输入，或随时复查交付的 PNG。独立校验只需要 Windows Python、NumPy、Pillow 和结果目录。

```powershell
python tools/shp_depth/run.py --stage prepare
python tools/shp_depth/run.py --stage verify
```

生成阶段默认使用 `vera20k-game-data`、WSL 发行版 `GPT-Ubuntu` 的 `/opt/miniforge3/envs/trellis2/bin/python` 和 `blender5.3/blender.exe`。可用 `--assets`、`--distro`、`--linux-python`、`--blender` 替换对应路径。用 `--workspace` 指向装有 `sources/TRELLIS.2`、`models/dinov3`、`models/rmbg-2.0` 和 `cache/huggingface` 的工作区。若这些目录就在 Oreo 仓库根目录，可以省略该参数。本地模型使用工作区已有的 TRELLIS.2、DINOv3 和缓存权重。读取零售 MIX 索引使用 PyCryptodome 或本机 Python 附带的 OpenSSL Blowfish 接口。直接读取散装 SHP 时无需这一步。

## 素材到深度图

| 步骤 | 操作 | 看哪里 |
|---|---|---|
| 1. 确定建筑状态 | 从实际生效的 ART 和剧场素材中选择主体、动画层、帧号与调色板。按从底到顶的顺序写入配方。| 本例读取零售 `ARTMD.INI`。完好待机使用 `GGWETH.SHP` 第 0 帧和 `SuperAnim=GAWETH_E` 对应的 `GGWETH_E.SHP` 第 0 帧。两层原画布都是 154 × 154。|
| 2. 合成 SHP | 解码各帧的原始矩形和偏移，以索引 0 作透明，再按配方偏移叠合。保留孔洞和原画布空白。只把给模型的副本裁切、放大和加透明边。| 检查 `GAWETH-source.png` 上大球、侧边小球和底座的位置。本例没有选取影子帧、损坏帧或充能电弧。|
| 3. 推断单一几何 | 从合成图运行本地 TRELLIS.2-4B 的 1024 级联形状推断。缓存保存在 `cache/shp-depth/<指纹>/mesh.npz`。| 背面和被挡住的支架是推断结果。单视图轮廓无法唯一确定其形状。|
| 4. 对齐游戏视角 | 固定等距俯角，本例取 30°。搜索模型方位、统一缩放和屏幕平移，让投影轮廓贴近原 SHP。| 正面表示游戏相机视角。可旋转模型做人工确认，尤其要检查近似对称的建筑。已知方位时在配方填写 `yaw_deg`。|
| 5. 采样三张图 | Blender 在原 SHP 的每个像素中心发一条正交射线，取首个交点。侧图改用共享的“南北位置 × 离地高度”网格，分别从东、西两端取首个交点。| 两张侧图使用同一个尺度、深度区间和行列方向。无需单独翻转西图。|
| 6. 标注外推并校验 | 正面裁回 SHP 可见区域。几何遗漏的零散像素在同一连通部件内取最近有效深度，并单独标注。独立无命中的部件保留未知。| 查看 `GAWETH-front-mask.png` 和 `depth.json`，确认哪些像素适合参与法线计算、精细遮挡或高光。|

## 读入游戏或着色器

三张深度图均为 **16 位单通道线性 PNG**。按数据纹理读入，关闭 sRGB 转换。0 为无数据；1 到 65535 为有效值，数值越大越靠近对应的观察者。只有 0 参与空背景判断。

| 文件 | 网格 | 用途 |
|---|---|---|
| `GAWETH-front.png` | 原始 SHP 画布，154 × 154 | 游戏相机看到的最前表面，可用于推导法线和比较局部遮挡。|
| `GAWETH-east.png`、`GAWETH-west.png` | 共享侧视网格，各 384 × 384 | 解码同一行列上的最东、最西表面，供沿东西变化的日照投影采样。中间若有多段空腔，单对极值只保存最外两端。|
| `GAWETH-front-mask.png` | 与正面图同尺寸，8 位 | 255 为射线命中推断几何，128 为外推，64 为有 SHP 像素但整个部件无命中，0 为透明。对细小部件可用此图限制外推区域的高光和投影。|
| `depth.json` | 元数据 | 记录输入路径与哈希、帧号、相机基向量、归一化坐标范围、标尺和验证数据。|

对有效像素，先计算 `d = (code - 1) / 65534`。正面深度用 `front.bounds` 解码为沿游戏相机朝向的坐标。侧图的 `x_min, x_max` 来自 `projection.side.x_bounds`。

```text
view_depth = front_min + d_front * (front_max - front_min)
east_x     = x_min + d_east * (x_max - x_min)
west_x     = x_max - d_west * (x_max - x_min)
thickness  = east_x - west_x
north      = u_min + (column + 0.5) * units_per_pixel
height     = z_max - (row + 0.5) * units_per_pixel
```

本例沿用此前建造厂测试的轴向约定，东沿地面指向画面右前方，北沿地面指向右后方。正面和侧图的 UV 含义不同。跨图查询应先利用正面像素及深度恢复三维位置，再投到侧图。所有坐标均为模型单位。若要与 Oreo 的单位或地形做遮挡，应先用建筑落点、地图方向和占地标定到相同的游戏坐标。

## 本次测试结果

| 检查 | 完好待机天气控制器 |
|---|---:|
| SHP 非透明像素 | 7,866 |
| 正面直接命中 / 外推 / 未知 | 7,643 / 223 / 0 |
| 最远外推距离 | 2.24 个原图像素 |
| 原始几何投影与 SHP 轮廓交并比 | 93.22% |
| 东西成对有效像素 / 负厚度像素 | 35,542 / 0 |
| 正面直接命中点回投到侧图后落入深度区间 | 99.92% |

回投检查使用已保存并重新读入的 16 位 PNG，允许侧图一个邻接像素和两个采样间距的深度误差，以容纳离散网格的边界差异。这项检查衡量三张图的坐标一致性。原画看不到的背面没有实测基准。

## 换成自己的 SHP

复制 `weather.json`，修改 `id`、状态说明、原画布尺寸、调色板和 `layers`。对散装文件可直接写 `"source": "mybuilding.shp"` 和 `"palette": "unittem.pal"`，路径相对 `--assets`。对归档文件按例子用 `::` 指定具体成员。没有 ART 的散装测试可省略 `art`。每层支持 `"offset": [dx, dy]`，单位为原画布像素；默认按画布中心对齐，随后应用额外偏移。

```powershell
python tools/shp_depth/run.py --recipe ./inputs/my-building.json --assets ./inputs/my-shp --output ./results/my-building-depth
python tools/shp_depth/run.py --recipe ./inputs/my-building.json --output ./results/my-building-depth --stage verify
```

若动画只改变灯光或电弧，可沿用静态主体深度，将发光层另行绘制。若盖板展开、炮塔转动或损坏后轮廓改变，应为不同几何状态分别选帧、生成和校验，再按实际 SHP 帧切换。

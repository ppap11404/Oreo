# ReShade 与 QGR 战场特效

Oreo 桌面版默认开启动画泛光和附近建筑、VXL 与 GLB 模型受光。其他战场特效按预设启用。着色器用 WGSL 编写，由 wgpu 在游戏启动时加载。激光滤镜和水面效果参考 TouM 的《ReShade for Yuri’s Revenge》2022-09-26 默认预设。

## 桌面版外置文件

- `RenderFilters/*.wgsl` 是面板中可选的独立滤镜。设置目录优先，同名文件缺失时读取安装目录。修改后从面板重新加载。参数仍保存在 `oreo-render-preset.json`。
- `RenderFilters/Core/` 保存水面、水面蒙版、云层、积雪、激光滤镜、FXAA、SMAA 和色觉校正的着色器。这里的文件不进入滤镜列表。改完重启游戏即可，无需编译。抗锯齿和色觉校正读取安装目录，其余特效允许在设置目录按同名文件覆盖。浏览器与移动端继续随程序提供显示校正和抗锯齿。
- QGR 水面和云层同时使用 `RenderAssets/DefaultPreset.ini` 与 `RenderAssets/reshade-shaders/Textures/`。缺失或编译失败时查看日志，其他可用的效果继续运行。
- 动画泛光、光束照明、VXL 和 GLB 法线投影、模型光照响应以及共享着色器接口随引擎编译。移走滤镜包后，默认泛光和模型动态受光仍可运行。昼夜时间、环境色和太阳方向由外置 `LiveBuildingLight.wgsl` 控制。建筑数据纹理仍从 `RenderAssets/BuildingDepth/` 加载。

## VXL 渲染档

对局中按 Ctrl+Shift+F7，在渲染调节首页点击「VXL 原版」切换到「VXL 精细 2x」。再次点击可恢复原版。点击「保存预设」后，下次启动会读取 `oreo-render-preset.json` 中的 `"vxl_surface": true`。旧预设缺少该项时使用原版。

精细档在横纵两个方向各采样两次，按阵营色换色后合成，结合表面法线调节高光和暗部。保留原有世界深度、地面阴影与动画光照，不改变 GLB 渲染档。透明混合路径允许半像素边缘，使用打包色的路径保留原轮廓。无法生成双倍采样图的姿态使用原图。该档会增加显存占用和动态姿态的绘制开销。

## 水面和激光

在游戏目录用 PowerShell 启用内置预设。

~~~powershell
$env:VERA20K_RESHADE = '1'
.\vera20k.exe -WIN
~~~

- 激光周围的画面随激光寿命折射，每帧最多取 64 条可见激光。
- 水面使用地形遮罩绘制波纹、折射和随离岸距离变化的颜色。海岸、高低差和桥梁附近的识别精度取决于地块形状和原画颜色。
- 启用内置预设时，设置 `VERA20K_QGR_WATER` 可指定 QGR 安装目录。引擎从该目录读取 `DefaultPreset.ini`、水面法线和天空贴图。设置 `VERA20K_QGR_SHORE_REFLECTION=1` 可开启模糊岸边倒影。

## 自定义着色器

Windows、Linux 和 macOS 桌面版在未暂停的对局中按 Ctrl+Shift+F7 打开渲染调节，选择“WGSL 滤镜”后进入“滤镜参数”。即使构建使用了 `--no-default-features`，也可以调节和保存滤镜，无需启用开发者叠加层。要调节昼夜，请从面板选择 `LiveBuildingLight.wgsl`。点击滑块右侧的数值可直接输入，百分比输入 `85` 即为 85%，角度可输入负数。按 Enter 或点击别处确认，Esc 取消，Tab 和 Shift+Tab 确认并切换到下一项或上一项。数值按参数范围和步长调整。

确认输入、松开滑块或恢复默认值时，游戏自动记住该文件的参数，包括饱和度、色相和亮度。关闭、切换或重启后，再选同名文件即可恢复。不同滤镜的同名参数互相独立。

“保存”决定启动时使用的滤镜和其他战场设置。关闭滤镜后再保存，下次启动时滤镜保持关闭，各文件的参数仍保留在设置目录的 `oreo-render-preset.json` 中。启动滤镜沿用 `wgsl_values`，其他文件的参数记录在 `wgsl_history`。环境变量指定的外部文件不写入滤镜库记录。

将 `VERA20K_RESHADE_WGSL` 设为 WGSL 文件的绝对路径。可单独启用，也可叠加在内置效果上。保存为 `desaturate.wgsl` 后重启游戏。

~~~wgsl
@fragment
fn main(input: VeraPixel) -> @location(0) vec4f {
    let color = vera_sample_color(input.position.xy);
    let luma = dot(color.rgb, vec3f(0.2126, 0.7152, 0.0722));
    return vec4f(mix(color.rgb, vec3f(luma), 0.6), color.a);
}
~~~

引擎会加入 `VeraPixel`、`vera_sample_color` 和 `frame`。采样和输出使用线性 RGB，`input.position.xy` 使用合成纹理的像素坐标，`input.local` 是战场内的 0–1 坐标。`frame.target_time` 依次提供合成宽度、高度和游戏时间（秒），`frame.viewport` 提供战场矩形，`frame.camera` 提供摄像机世界坐标和缩放。自定义效果在战场合成后、血条和侧栏绘制前运行。WGSL 读取或校验失败会写入日志，其他已启用的效果继续运行。

## 动画泛光和建筑、模型受光

按 Ctrl+Shift+F7，在战场特效中调节“动画泛光”并保存。设置目录的 `oreo-render-preset.json` 中，`bloom` 范围为 0 到 2，旧预设默认取 1。设为 0 会同时关闭本效果的炫光、建筑反光和模型受光。

火焰、爆炸、闪电、能量特效和火花按画面中的光源提取颜色，电弧、激光和辐射束沿实际线段发光。渲染器用半分辨率光晕和八分之一分辨率的漫射光场计算邻近照明。带深度素材的建筑按表面法线和光场梯度增强朝光面的反光。该近似依赖屏幕中的可见光源，不计算逐光源的三维遮挡。没有建筑深度素材的区域仍有光晕。无需选用日照滤镜。

VXL 和 GLB 模型共用同一片漫射光场。VXL 按体素法线及当前部件姿态计算受光，GLB 按网格法线和材质法线贴图计算。朝向光源的一侧更亮，背面保留少量散射光。GLB 的自发光和不受光区域、模型投影不参与定向补光。多个光源的方向取自屏幕光场的合成梯度，屏幕外光源和逐光源投影不在计算范围内。

## QGR 云层与索引泛光

~~~powershell
$env:VERA20K_QGR_CLOUD = 'D:\QGR\reshade-shaders\Textures\cloud_map.jpg'
$env:VERA20K_QGR_BLOOM_ART = 'D:\QGR\artmd.ini'
~~~

- `CloudMapMag` 读取 QGR 的原始云图，按战场坐标和时间滚动，应用云影和沿固定光照方向的柔光。QGR 默认云采样分支直接读取云图，跳过旧插件的深度调试通道。
- `IndexedNeoBloom` 内置常见动画名称和素材别名。模组可用上述 ART 路径补充发光动画。对应节内写 `FXLightEnable=yes` 启用，写 `no` 禁用。`FXLightMaskValue` 默认为 94，0 关闭，`FXLightMaskValueHigh` 为颜色滤镜编号（0–6）。

云层和泛光可以分别启用，在血条和侧栏之前合成。云光和模糊核采用简化实现。旧插件的纹理动画遮罩、每像素深度遮挡和镜头污渍需单独接入。该 QGR 预设本身关闭了镜头污渍、曝光适应和深度泛光。旧版 `.fx` 技术体、ReShade 叠加菜单、对象级着色器和地图触发动作也需单独移植。

## 建筑深度图库

[三向深度烘焙说明](../../tools/shp_depth/README.md)介绍建筑深度图的坐标、编码和生成步骤。

## 动态建筑受光与投影

桌面版使用 [LiveBuildingLight.wgsl](../../RenderFilters/LiveBuildingLight.wgsl) 按当前视野和建筑位置计算日照、投影与爆炸光。可见的 VXL（含精细 2×）和 GLB 表面使用当前姿态的法线响应太阳方向，并接收建筑投影。关闭动画泛光仍然保留日照。GLB 中显式标记为不受光的材质保留原色。该滤镜需要与支持模型法线的程序配套更新。从 WGSL 滤镜菜单选用或在游戏目录指定绝对路径。

~~~powershell
$env:VERA20K_RESHADE_WGSL = (Resolve-Path .\RenderFilters\LiveBuildingLight.wgsl).Path
.\vera20k.exe -WIN
~~~

起始时刻（`hour`）接受 `18:30` 这样的时分输入。昼夜周期（`cycle`）以游戏秒计，默认 480 秒。要固定在黄昏，请把周期设为 0，起始时刻设为 `18:30`。`blast` 调节该滤镜额外提供的爆炸照明和炫光，设为 0 仅关闭这部分。滤镜使用模拟帧计时。只有接入的可见爆炸动画会提供光源。

外置数据纹理包含 361 种建筑和工事。给新建筑添加或替换受光数据时，将 [导出的单栋 PNG](../../tools/shp_depth/README.md) 放在设置目录的 `RenderAssets\BuildingDepth\<Rules ID>.png` 后重新启动游戏。设置目录中的有效文件优先，缺失或损坏时可使用安装目录中的同名文件。没有匹配几何、建造中、出售中或不符合主体帧条件的建筑保留原投影。效果在战场画面上合成，遮挡区间会近似填充空腔，精细结构、动画帧和复杂坡面的光影可能有偏差。

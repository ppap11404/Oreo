# ReShade 与 QGR 战场特效

VERA20K 原生绘制这组桌面特效，默认关闭。着色器用 WGSL 编写，由 wgpu 在游戏启动时加载。内置激光和水面效果参考 TouM 的《ReShade for Yuri’s Revenge》2022-09-26 默认预设。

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

## QGR 云层与索引泛光

~~~powershell
$env:VERA20K_QGR_CLOUD = 'D:\QGR\reshade-shaders\Textures\cloud_map.jpg'
$env:VERA20K_QGR_BLOOM_ART = 'D:\QGR\artmd.ini'
~~~

- `CloudMapMag` 读取 QGR 的原始云图，按战场坐标和时间滚动，应用云影和沿固定光照方向的柔光。QGR 默认云采样分支直接读取云图，跳过旧插件的深度调试通道。
- `IndexedNeoBloom` 从指定 ART 读 `FXLightEnable`、`FXLightMaskValue`、`FXLightMaskValueHigh`。可见动画按动画类型匹配，透明的 SHP 像素跳过泛光提取。省略强度时取 94，省略索引时使用白色滤镜。提取、水平模糊、垂直模糊和最终合成为独立通道。战场还应用 QGR 预设的昼夜系数。

云层和泛光可以分别启用，在血条和侧栏之前合成。云光和模糊核采用简化实现。索引泛光当前覆盖普通 SHP 动画，旧插件的纹理动画遮罩、每像素深度遮挡和镜头污渍需单独接入。该 QGR 预设本身关闭了镜头污渍、曝光适应和深度泛光。旧版 `.fx` 技术体、ReShade 叠加菜单、对象级着色器和地图触发动作也需单独移植。

## 建筑深度图库

[三向深度烘焙说明](../../tools/shp_depth/README.md)介绍建筑深度图的坐标、编码和生成步骤。

## 动态建筑受光与投影

桌面版使用 [LiveBuildingLight.wgsl](../../RenderFilters/LiveBuildingLight.wgsl) 按当前视野和建筑位置计算日照、投影与爆炸光。将文件放在设置目录的 `RenderFilters` 下，从 WGSL 滤镜菜单选用或在游戏目录指定绝对路径。

~~~powershell
$env:VERA20K_RESHADE_WGSL = (Resolve-Path .\RenderFilters\LiveBuildingLight.wgsl).Path
.\vera20k.exe -WIN
~~~

`hour` 调节起始太阳时刻，`cycle` 调节昼夜周期秒数，设为 0 可固定时间。`blast` 调节爆炸照明和炫光，设为 0 关闭。滤镜使用模拟帧计时。只有接入的可见爆炸动画会提供光源。

内置图集包含 361 种建筑和工事。给新建筑添加或替换受光数据时，将 [导出的单栋 PNG](../../tools/shp_depth/README.md) 放在设置目录的 `RenderAssets\BuildingDepth\<Rules ID>.png` 后重新启动游戏。有效的外部文件优先，未提供或校验失败的文件回退到内置条目。没有匹配几何、建造中、出售中或不符合主体帧条件的建筑保留原投影。效果在战场画面上合成，遮挡区间会近似填充空腔，精细结构、动画帧和复杂坡面的光影可能有偏差。

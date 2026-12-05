# ReShade 战场效果与 HLSL

这是一项桌面端渲染实验，默认关闭。内置效果以 TouM 的《ReShade for Yuri’s Revenge》2022-09-26 默认预设为参考。启动时用 Microsoft DXC 编译 HLSL，VERA20K 通过 wgpu 校验后在游戏自己的战场合成纹理上绘制。

- `BlitLaser` 在可见的原生激光周围折射画面，强度随激光寿命衰减。每帧最多取 64 条激光。正常激光线和血条随后照常绘制。
- `ShowWaterDepthMap` 在普通尺寸的水域地块上绘制波纹、折射和随离岸距离变化的颜色。离岸距离由附近地块估算，波纹随地图移动。海岸过渡、高低差和桥梁附近的识别精度取决于地块形状和原画颜色。

在游戏目录用 PowerShell 启动实验构建。把 `VERA20K_DXC` 设为支持 SPIR-V 的 DXC，例如微软 [DirectXShaderCompiler 官方发布包](https://github.com/microsoft/DirectXShaderCompiler/releases)。如果该版本已在 PATH 中，可以省略这一行。

```powershell
$env:VERA20K_DXC = 'C:\tools\dxc\bin\x64\dxc.exe'
$env:VERA20K_RESHADE = '1'
.\vera20k.exe -WIN
```

指定 `VERA20K_RESHADE_HLSL` 可在战场加载自定义像素着色器。该选项可以独立启用，也可以和内置预设一起使用。着色器入口是 `main`，目标为 `ps_6_0`。内置和自定义着色器均在启动时编译，修改后重新启动即可。DXC 或 GPU 校验失败会写入游戏日志，其余已通过校验的效果继续工作。

```hlsl
#include "vera_reshade.hlsli"

float4 main(VeraPixel input) : SV_Target
{
    float4 color = VeraSampleColor(input.position.xy);
    float luma = dot(color.rgb, float3(0.2126, 0.7152, 0.0722));
    return float4(lerp(color.rgb, luma.xxx, 0.6), color.a);
}
```

保存为 `desaturate.hlsl`，将 `$env:VERA20K_RESHADE_HLSL` 指向它的绝对路径。引擎自动提供 HLSL 头文件。采样和输出使用线性 RGB，采样坐标以合成纹理像素为单位，`input.local` 是战场内的 0–1 坐标。头文件还提供战场矩形、游戏时钟和摄像机信息。后处理在战场范围内、血条和侧栏绘制前运行。

## QGR 的云层和索引泛光

两个选项可以各自启用，也可以叠加。启动时使用同一个 DXC 编译 HLSL。

```powershell
$env:VERA20K_QGR_CLOUD = 'D:\QGR\reshade-shaders\Textures\cloud_map.jpg'
$env:VERA20K_QGR_BLOOM_ART = 'D:\QGR\artmd.ini'
```

- `CloudMapMag` 读取 QGR 的原始云图，按战场坐标和时间滚动，应用云影和沿固定光照方向的柔光。QGR 默认云采样分支直接读取云图，跳过旧插件的深度调试通道。
- `IndexedNeoBloom` 从指定 ART 读 `FXLightEnable`、`FXLightMaskValue`、`FXLightMaskValueHigh`。可见动画按动画类型匹配，透明的 SHP 像素跳过泛光提取。省略强度时取 94，省略索引时使用白色滤镜。提取、水平模糊、垂直模糊和最终合成为独立通道。战场还应用 QGR 预设的昼夜系数。

这两个效果在血条和侧栏之前合成。云光和模糊核采用简化实现。索引泛光当前覆盖普通 SHP 动画，旧插件的纹理动画遮罩、每像素深度遮挡和镜头污渍需单独接入。该 QGR 预设本身关闭了镜头污渍、曝光适应和深度泛光。旧版 `.fx` 技术体、ReShade 叠加菜单、对象级着色器和地图触发动作也需单独移植。

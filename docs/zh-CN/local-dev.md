# `local-dev` 开发汇总

## 地形素材与动画

- 地形可以用 DDS 替换 TMP 的地表图像。高度、坡道、地表类型和遮挡仍由 TMP 提供。当前将 DDS 解码为 RGBA，再按原版地块画布上传图集。
- `TileAnim` 可以读取 `.anim.json`。`sheet` 按从左到右、从上到下的顺序读取精灵图。`sequence` 按清单顺序读取独立帧。两种布局都接受 PNG、WebP 和 2D DDS，沿用 ART 中的动画速度和循环设置。
- 三阵营测试场用同一组 12 帧制作了两座瀑布，分别读取 DDS 精灵图和独立 DDS 帧。后台渲染确认两座瀑布逐帧一致并循环回首帧。 [素材配置](../en/picture-model-art.md#terrain-animation-pictures)

## PNG 渲染与 VXL 查看器

- 图片精灵保留逐像素半透明。PNG/APNG 的 16 位精度保留到图片合成、缩放和多级纹理生成。`.anim.json` 的精灵图和逐帧输入目前会统一转换成 8 位 APNG。桌面端可用 `VERA20K_PICTURE16=1` 试用 FP16 战场合成，最终仍以 SDR 输出。 [图片格式](../en/picture-model-art.md#formats-png-or-webp)
- 离线对局的暂停菜单可切换地图迷雾，便于检查地形。
- Windows 的 `vxl-viewer` 可单独启动，支持拖入 `.vxl`，也可以按素材名从游戏档案读取。它会读取配套的 HVA、炮塔、炮管、调色板和 VPL，显示八个朝向，可选择动画帧、阵营色、光照强度、方位、仰角和昼夜预设。默认光照通过旧版像素对照。

## ReShade 与 QGR 的 HLSL 效果

- 桌面实验默认关闭。可用 DXC 在启动时编译自定义 HLSL，内置水面波纹与折射、激光扭曲，也接入了 QGR 的滚动云影 `CloudMapMag` 和 SHP 动画索引泛光 `IndexedNeoBloom`。
- QGR 高通锐化已通过外部 HLSL 测试。云光和模糊核采用简化实现，旧插件的贴图动画遮罩和逐像素深度遮挡尚待接入。 [启动与着色器配置](reshade-hlsl.md)

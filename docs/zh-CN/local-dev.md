# `local-dev` 开发汇总

## 地形素材与动画

- 地形可以用 DDS 替换 TMP 的地表图像。高度、坡道、地表类型和遮挡仍由 TMP 提供。当前将 DDS 解码为 RGBA，再按原版地块画布上传图集。
- `TileAnim` 可以读取 `.anim.json`。`sheet` 按从左到右、从上到下的顺序读取精灵图。`sequence` 按清单顺序读取独立帧。两种布局都接受 PNG、WebP 和 2D DDS，沿用 ART 中的动画速度和循环设置。
- 三阵营测试场用同一组 12 帧制作了两座瀑布，分别读取 DDS 精灵图和独立 DDS 帧。后台渲染确认两座瀑布逐帧一致并循环回首帧。 [素材配置](../en/picture-model-art.md#terrain-animation-pictures)

## PNG 渲染与 VXL 查看器

- 图片精灵保留逐像素半透明。PNG/APNG 的 16 位精度保留到图片合成、缩放和多级纹理生成。`.anim.json` 的精灵图和逐帧输入目前会统一转换成 8 位 APNG。桌面端可用 `VERA20K_PICTURE16=1` 试用 FP16 战场合成，最终仍以 SDR 输出。 [图片格式](../en/picture-model-art.md#formats-png-or-webp)
- 离线对局的暂停菜单可切换地图迷雾，便于检查地形。
- Windows 的 `vxl-viewer` 可拖入 .vxl 或输入素材名按回车从档案读取，自动匹配 HVA、炮塔、炮管、调色板和 VPL。右侧可换阵营色、切换 YR / TS 光照、调昼夜和直接输入光照参数。
  - 默认使用「精细 2×」，在 CPU 上按游戏 1 倍视图的法线、每轴两次采样和边缘覆盖规则合成。按 V 切换原版，按 1 / 2 / 3 切换单视图、八方向、并排对比。两侧共用朝向和动画帧。
  - 左右拖动或按 ← / → 转向，滚轮缩放，F 适应窗口，P 按屏幕像素 1∶1 显示。空格播放或暂停 HVA，方括号切帧。Ctrl+O 打开文件，Ctrl+S 按右侧选中的渲染模式导出当前帧和朝向的透明 PNG。
  - 命令行默认保持原版八方向输出。精细预览示例为 `vxl-viewer.exe --sheet preview.png GTNK --style surface --lighting yr --map day`，可改为 `--style native` 或 `--lighting ts`。

## ReShade 与 QGR 的战场特效

- 水面波纹和折射、激光扭曲、QGR 滚动云影和 SHP 动画索引泛光都使用 WGSL。桌面实验默认关闭。 [启动与自定义着色器配置](reshade-wgsl.md)

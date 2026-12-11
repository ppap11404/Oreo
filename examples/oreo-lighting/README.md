# Oreo 动态光照预览

三个预览基于「设计Oreo动态光照方案」里的三向深度样例。每张地图配一份 WGSL，包含该地图的建筑位置、表面法线、材质分类和遮挡数据。

| 场景 | 建筑与工事 | 测试地图 |
| --- | ---: | --- |
| `allied` 盟军 | 23 | [Oreo-Allied-Blast-Replay.map](Oreo-Allied-Blast-Replay.map) |
| `soviet` 苏联 | 18 | [Oreo-Soviet-Lighting-Test.map](Oreo-Soviet-Lighting-Test.map) |
| `yuri` 尤里 | 22 | [Oreo-Yuri-Lighting-Test.map](Oreo-Yuri-Lighting-Test.map) |

## 运行

使用从 Oreo 主线编译的桌面程序和本机游戏数据。源码构建输出 `vera20k.exe`，已命名的 Oreo 客户端可指定 `Oreo.exe`。从仓库根目录运行，将路径换成实际位置。

```powershell
python tools/preview_oreo_lighting.py allied --game 'C:/Games/Oreo/vera20k.exe' --assets 'C:/Games/RA2' --hour 8.5
```

把 `allied` 换成 `soviet` 或 `yuri` 可打开另两张图。08:30 与 15:30 适合比较受光和投影方向。用 `--hour 22` 开夜景，进入后点击右侧防御栏的 **Replay Explosions**，查看火球照亮建筑和附近地面时的炫光。开局载入的着色器可能需要片刻编译。

默认桌面开发构建支持 **Ctrl+Shift+F7 → WGSL 滤镜 → 滤镜参数**。可在同一局调 **太阳时刻**、**爆炸照明** 和 **火球炫光**。启动脚本为每次预览建立独立配置，音效、语音和音乐均为 0。

## 从 Oreo 客户端的战役栏进入

使用包含本次改动的 Oreo 构建，从仓库根目录运行下面的命令。安装脚本会在现有战役列表中加入三张图，并保留已有条目。重启客户端后，在 **战役** 中选择「Oreo 动态光照测试」。进图时自动载入对应 WGSL，默认太阳时刻是 08:30。战役滤镜的调整在该次对局内生效。

~~~powershell
python tools/install_oreo_lighting_campaigns.py 'C:/Games/Oreo-CnCNet/Game'
~~~

## 建筑深度图资源

[BuildingDepth.zip](../../RenderAssets/BuildingDepth.zip) 收录 361 个建筑与工事。入口 `index.json` 和 `index.csv` 按建筑 ID 索引三向 16 位深度图、法线、材质索引、置信度蒙版和对齐数据。压缩包里的图可供继续烘焙使用。战役预览直接使用各自 WGSL 中已经按场景摆位烘焙的数据。

## 三向深度

正面深度与静态 SHP 对齐，用于计算可见表面的法线。东西侧使用相同的采样网格，用于估计建筑体积和地面投影。烘焙数据绑定地图坐标，所以卷屏时光照跟随场景。火球着色由预设爆点和火球图像共同驱动。数据纹理格式和单栋建筑的生成方法见 [SHP 深度烘焙](../../tools/shp_depth/README.md)。

样例使用测试地图里完好状态的固定建筑与爆点。移动建筑、替换素材或换地图需重新烘焙。船坞吊臂、细杆和树状轮廓的深度拟合精度有限。

# 设计稿（以仓库为准）

这个文件夹是 VoxelBase 全部界面设计的**唯一来源**。各个 agent（Claude、Codex……）之间交换设计，都通过这里，不通过聊天记录或外部链接。

设计画布 https://claude.ai/artifact/4AE1LK3kkk8nqAsf5p2Qz1 是**给用户看、给用户评论的展示副本**，可能落后于这里。两者不同时，以仓库为准。

## 文件

| 文件 | 内容 |
|---|---|
| `<Board>.dc.html` | 一张画板的完整源码（Design Component 格式：HTML + `{{…}}` 模板 + 末尾的 `class Component` 逻辑）。文字、数值、交互都在里面，直接读源码就能知道设计是什么。 |
| `canvas.json` | 画板在画布上的位置、标题、顺序，以及每一行的标题（`notes`）。 |
| `assets/` | 画板引用的图片，用相对路径 `assets/xxx.png`。 |
| `assets/canvas-blobs.json` | 每张本地图片在画布上的地址（`/_blob/<id>`），发布到画布时用来换回去。 |

画板的状态（已实现、待确认、被否决）记在 `docs/HANDOFF.md` §3 和 §7，不记在这里。

## 规则

1. **先改这里，再发布。** 新设计或修改先写进这个文件夹并提交，然后（如果用户要看）再发布到画布。
2. **画布上的改动要带回来。** 用户在画布上直接改了画板，下一个 agent 先把画布上的版本读下来、和这里比较，再把用户的改动合进这里。不要用画布整个覆盖这里：这里可能有画布上没有的新画板或更新的版本。
3. **图片放进 `assets/`。** 不要在画板里写 `/_blob/...`。新图片上传到画布后，把对应关系加进 `canvas-blobs.json`。
4. **一张画板一个文件。** 新画板同时加进 `canvas.json` 的 `boards` 和 `order`；位置不要压住别的画板。

## 发布到画布

1. 用 Artifact 工具 `list`（`scope: "files"`）看画布上现有的文件。
2. 把要发布的画板复制到一个临时文件夹的 `project/` 下，按 `canvas-blobs.json` 把 `assets/xxx.png` 换成 `/_blob/<id>`。没有对应 id 的图片，先用 `asset: true` 上传，再把新 id 记进 `canvas-blobs.json`。
3. 读画布上最新的 `project/canvas.json`，只加或改这次发布的画板条目，其余保持原样。
4. `publish`：`url` 为画布地址，`root` 为临时文件夹，`files` 列出改过的 `project/<Board>.dc.html`（和 `project/canvas.json`，如果布局变了）。

## 2026-11-30 的同步状态

- 画布上有、这里也有：全部画板。
- 只在这里、尚未发布到画布：Compact、InspectorSurface、Readouts、ReadoutEdges、ReadoutCorners、ReadoutDots、ReturnStart、StartMotion、Triptych。
- 这里比画布新：Balanced、Fill、FourD、Start。
- 2026-11-30 新增并已发布：Formats（文件格式与被试，第二版；规格见 `../formats.md`）。
- 2026-11-30 新增并已发布：Browse、Layers、TimeDrawer、Layouts、ChartGrammar、ChartMotion、ChartSystem（ChartMotion 的影像在画布上换成了画布地址）。
- 2026-12-01 新增并已发布：Walk（用真实数据走一遍后的六个决定）。画布上的 Browse 位置与 Forms 尺寸已合并回这里。
- 2026-12-01 新增并已发布：Picks（分割下拉、文件侧栏开合；LED 边框两节用户放弃后删去）。
- 2026-12-01 新增并已发布：Views（行放大、点视图不搬家、3D 开关）。
- 2026-12-01 新增并已发布：LayoutBar（布局条：点阵字形、位置、动效）。Views 标出了用户的选择。
- 2026-12-01 新增并已发布：LayoutGlyphs（布局字形六版，含 3D ONLY）。LayoutBar 改为第二版。
- 2026-12-01 新增并已发布：Implicit（看法是隐含的、可组合的：去掉标题条的看法行，五个看法拆成就地的动作，记住叠了什么）。
- 2026-12-01 定稿并已实现：LayoutBar 选 B 细线框（不写名字、键位，没有 3D 圆环）；LayoutGlyphs 未采用。
- 2026-12-01 新增并已发布：MainView（换主视图四版：名字即选择 / 拖标题条 / 小格标题条按钮 / 大格视图点）。
- 2026-12-01 定稿并已实现：MainView 选 B 拖标题条换位；MAIN / BACK 小字和双击标题条已删。
- 2026-12-01 新增并已发布：Volume3D（没有分割的 3D：等值面 / MIP；十字线当刀切开；每个被试的同一个文件并排对比），待确认。
- 2026-12-01 新增并已发布：InstaCorr（只开功能像 / 当结构像的图层两种情形；跟着 run 出现的入口；种子与十字线分开；设置在 LAYERS 页），待确认。
- 2026-12-01 新增并已发布：SwapMotion（拖标题条换格的动效：抓起 / 经过 / 放回一组，放下三种）。
- 2026-12-01 新增并已发布：Narrow（半屏打开文件夹不进小屏：选定 A 抽屉浮起；读数卡选定 B 一条线；均已实现）。
- 2026-12-01 新增并已发布：SwapColumn（从大格拖回侧列只认整列、自动排；换视图选定 B 点，只在单视图；均已实现）。
- 2026-12-01 新增并已发布：MeshAlone（不带影像单独打开网格：打开后看见什么、之后来了影像、多个网格、放在哪里），待确认。
- 2026-12-01 新增并已发布：FolderRows（打开 format-qa 后：本层文件不用 ./、长名字不伸出侧栏、一个增强型文件几个体积就几行、没有空间信息的影像）；定稿 01 A、02 B、03、04 A，已实现。
- 2026-12-01 新增并已发布：Folders（同时打开几个文件夹：A 叠在侧栏 / B 顶部切换 / C 按被试合并；多层子文件夹：A 树并压缩单线链 / B 平铺两行标题 / C 一层层进；DICOM 检查跟文件夹还是按检查；05 拿掉文件夹），待确认；D3Reveal（3D 开关时卡里选项的展开动画、开关样式、视图 3D 格一起滑），定稿 01 A、03 A，已实现。
- 2026-12-01 定稿并已实现：Folders（几个文件夹叠在侧栏 01 A、子文件夹成树 02 A、检查跟着文件夹 03 A、04、拿掉 05）。

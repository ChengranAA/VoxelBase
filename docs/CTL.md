# voxelbase ctl

<!-- Generated from crates/vb-app/src/ctl.rs by
     `cargo run -p vb-app --example ctl_doc`; a test compares it. Do not edit. -->

从命令行控制正在用的 VoxelBase（画板 Ctl）。共 308 条命令；● 15 条要人在 App 里点头。

Control the running VoxelBase from the command line (board Ctl). 308 commands; ● 15 need a person to agree in the app.

## 会话 · Session

| 命令 · Command | 说明 | Help | ● |
|---|---|---|---|
| `help [CMD…]` | 说明和例子；不带参数时列出全部命令 | Help and examples; all commands without an argument |  |
| `version` | App 和协议版本 | App and protocol version |  |
| `commands [--group G]` | ⌘K 里的全部命令和它们的代号 | Every ⌘K command with its code |  |
| `do CODE` | 执行一条 ⌘K 命令，和在 ⌘K 里选它一样 | Run a ⌘K command, as if picked in ⌘K |  |
| `status` | 现在的一切：文件、尺寸、十字线、布局、工具、图层、3D、帧 | Everything now: file, size, crosshair, layout, tool, layers, 3D, frame |  |
| `wait [--for convert\|load\|clusters]` | 等到画面停稳，或某件事做完 | Wait until the screen settles, or a job is done |  |
| `watch` | 一行一个事件往外流：十字线动了、换文件、保存…… | Stream events, one per line: crosshair moved, file changed, saved… |  |
| `run FILE` | 一个文件里一行一条命令，每行等上一行做完（加载完）再走，出错就停 | Run a file of commands, one per line, each once the one before is done (loaded); stop at the first error |  |
| `quit` | 退出（⌘Q）；有没存的改动时和手动一样先问 | Quit (⌘Q); asks first about unsaved edits, as by hand |  |

## 输入（测试用） · Input (for tests)

| 命令 · Command | 说明 | Help | ● |
|---|---|---|---|
| `input move X Y [--held] [--right] [--mods M]` | 指针移到窗口里 X Y（逻辑像素；--held 按着左键，加 --right 是右键） | Move the pointer to X Y in the window (logical pixels; --held: left button down, with --right the right one) |  |
| `input click X Y [--right] [--double] [--mods M]` | 在 X Y 点一下（--mods shift+ctrl+alt+cmd） | Click at X Y (--mods shift+ctrl+alt+cmd) |  |
| `input down X Y [--right] [--mods M]` | 在 X Y 按下鼠标 | Press the mouse button at X Y |  |
| `input up X Y [--right] [--mods M]` | 在 X Y 松开鼠标 | Release the mouse button at X Y |  |
| `input wheel X Y N [--mods M]` | 在 X Y 滚 N 格（正数向上） | Scroll N steps at X Y (positive: up) |  |
| `input key K` | 按一个键（escape、ctrl-z、cmd-k、shift-a……） | Press a key (escape, ctrl-z, cmd-k, shift-a…) |  |
| `input type TEXT…` | 打字，像在键盘上敲进当前输入框 | Type text into the focused field, as on the keyboard |  |
| `window size W H` | 窗口大小（逻辑像素） | Window size (logical pixels) |  |

## 打开与文件 · Open and files

| 命令 · Command | 说明 | Help | ● |
|---|---|---|---|
| `open PATH [--labels F] [--overlay F]… [--mesh F]` | 打开文件、文件夹或被试名；等转换完 | Open a file, folder or subject; waits for conversion |  |
| `folder add PATH` | 侧栏多一个文件夹 | Add a folder to the sidebar |  |
| `folder unload [PATH]` | 从侧栏拿掉文件夹 | Take a folder off the sidebar |  |
| `folder rescan` | 重新扫一遍文件夹 | Scan the folder again |  |
| `files [--filter TEXT]` | 当前文件夹的文件，一行一个，带进度 | Files of the folder, one per line, with progress |  |
| `subjects` | 当前文件夹的被试 | Subjects of the folder |  |
| `image next\|prev` | 换影像 | Next or previous image |  |
| `subject next\|prev [--underlay-only]` | 换被试（带着图层） | Next or previous subject (with the layers) |  |
| `recent` | 起始页的最近 | The start page's recent list |  |
| `recent forget N [--folder]` | 从最近里去掉 | Forget an entry of the recent list |  |
| `block keep` | 留下工作区的块 | Keep the workspace block |  |
| `block list` | 列出工作区的块 | List the workspace blocks |  |
| `block go N` | 去某一块 | Go to a block |  |
| `block close N` | 关掉某一块 | Close a block |  |
| `block dup` | 复制当前块（⌘D） | Duplicate the block (⌘D) |  |
| `block rename N NAME` | 块改名 | Rename a block |  |
| `browse keep\|off` | 浏览位留下或收起 | Keep or fold the browse slot |  |
| `file kind image\|labels\|rgb` | FILE 页的 OPEN AS：按影像、标签还是 RGB 读这个文件 | FILE page OPEN AS: read the file as an image, labels or RGB |  |
| `file info F` | 文件名片：大小、体素、扫描参数 | File card: size, voxels, scan parameters |  |
| `file reveal F` | 在 Finder 或文件夹中显示 | Show in Finder or the folder |  |
| `page NAME\|close` | 打开检查栏的一页（layers、tool、3d、notes、file……），或收起 | Open an inspector page (layers, tool, 3d, notes, file…) or close it |  |
| `header` | FILE 页：格式、矩阵、方向、缩放、空间、采集参数、来源（不含病人信息） | FILE page: format, matrix, orientation, scaling, space, acquisition, origin (no patient data) |  |
| `files select F…` | 选几个文件 | Pick files |  |
| `files select all` | 选中列表里的全部（⌘A） | Pick every listed file (⌘A) |  |
| `files place [--to on-screen]` | 把选中的放上台（↵） | Put the picked files on screen (↵) |  |
| `seg choose F\|none` | 打开影像时用哪个分割 | Which segmentation opens with the image |  |

## 看切片 · Slices

| 命令 · Command | 说明 | Help | ● |
|---|---|---|---|
| `crosshair X Y Z [--voxel]` | 十字线到某点（mm，或体素） | Crosshair to a point (mm, or voxels) |  |
| `step DX DY DZ` | 十字线按体素走 | Move the crosshair by voxels |  |
| `slice N [--pane P]` | 翻层 | Page slices |  |
| `slice go K [--pane P]` | 跳到某一层（邻层条上点一层） | Jump to a slice (as in the strip) |  |
| `zoom F [--pane P]` | 缩放 | Zoom |  |
| `pan DX DY [--pane P]` | 平移 | Pan |  |
| `view reset` | 复位视图（0） | Reset the view (0) |  |
| `layout single\|quad\|main\|montage\|pair` | 布局 | Layout |  |
| `pane main ax\|cor\|sag\|3d` | 换主视图 | Which view is the main one |  |
| `montage step N` | 胶片层距 | Montage slice spacing |  |
| `montage columns N` | 胶片几列 | Montage columns |  |
| `strip on\|off` | 邻层条 | Neighbour strip |  |
| `grid on\|off` | 体素网格线 | Voxel grid lines |  |
| `oblique tilt yaw\|pitch DEG [--pane P]` | 斜切：绕竖轴（yaw）或横轴（pitch）转几度 | Tilt the cut: about the vertical (yaw) or horizontal (pitch) axis, in degrees |  |
| `oblique reset` | 斜切复位 | Reset the tilt |  |
| `colormap gray\|hot` | 底图色图 | Underlay colour map |  |
| `space mni\|tal\|native` | 读数的坐标空间 | Coordinate space of the readout |  |
| `pair link on\|off` | 并排时两边联动 | Link the two sides of a pair |  |

## 读数与窗宽 · Readout and window

| 命令 · Command | 说明 | Help | ● |
|---|---|---|---|
| `value [X Y Z]` | 底图、标签、每个图层、DEPTH、REGION 的值 | Values of underlay, label, each layer, DEPTH, REGION |  |
| `window LO HI [--layer N]` | 窗宽窗位（可给某一层） | Window (or a layer's window) |  |
| `window auto [--layer N]` | 窗宽回到自动 | Window back to automatic |  |
| `histogram [--bins N]` | WINDOW 背后的直方图 | Histogram behind WINDOW |  |
| `shot FILE [--device] [--pane P] [--size WxH] [--3d]` | 截整窗成 PNG，画面停稳后才拍；--device 按屏幕的实际像素（--pane、--size、--3d 还没接） | Screenshot the window as PNG once the screen settles; --device in the display's own pixels (--pane, --size, --3d not yet) |  |
| `copy` | 把一行读数复制到剪贴板（⌘C） | Copy the readout line (⌘C) |  |

## 图层 · Layers

| 命令 · Command | 说明 | Help | ● |
|---|---|---|---|
| `layer list` | 现在的图层 | The layers now |  |
| `layer candidates` | 可叠上的清单 | What can be laid on |  |
| `layer add F` | 叠上文件 | Lay a file on |  |
| `layer lay CANDIDATE` | 叠上候选 | Lay a candidate on |  |
| `layer remove N` | 卸下图层 | Take a layer off |  |
| `layer show\|hide N` | 显示或隐藏图层（N 可以是 all） | Show or hide a layer (N may be all) |  |
| `layer current N` | 当前层 | Make a layer current |  |
| `layer move N up\|down` | 图层上下移 | Move a layer up or down |  |
| `layer move N to K` | 图层移到第 K 位 | Move a layer to place K |  |
| `layer under N` | 当底图 | Make a layer the underlay |  |
| `layer take-under` | 拿走网格下面垫的影像 | Take away the image under the grid |  |
| `layer frame N K` | 多帧图层换帧 | Frame of a multi-frame layer |  |
| `layer set N threshold V` | 阈值（和输入框同样写法，如 3.1、"p .001"） | Threshold (as typed in the field, e.g. 3.1, "p .001") |  |
| `layer set N by z\|p\|q` | 阈值按什么 | Threshold by z, p or q |  |
| `layer set N range auto\|sym` | 色带范围 | Colour range |  |
| `layer set N range fixed LO HI` | 固定色带范围 | Fixed colour range |  |
| `layer set N edge hard\|linear\|quad` | 边缘 | Edge |  |
| `layer set N outline on\|off` | 描边 | Outline |  |
| `layer set N min V` | 最小值 | Minimum |  |
| `layer set N grid block\|smooth\|auto` | 插值 | Interpolation |  |
| `layer set N join 6\|18\|26` | 团怎么连：共面 6、共边 18、共角 26（默认，同 FSL） | How clusters join: faces 6, edges 18, corners 26 (default, as FSL) |  |
| `layer set N sign ±\|+\|−` | 正负号 | Sign |  |
| `layer set N map NAME [--reverse] [--bands K] [--opacity F]` | 色带 | Colour map |  |
| `layer hang N on M [--cut] [--limit]` | 按另一张图切（挂层） | Cut by another image (hang) |  |
| `layer unhang N` | 取消挂层 | Unhang |  |
| `layer anyway N` | 不同空间时仍然叠上 | Lay on anyway, across spaces |  |
| `layer shape pial\|white\|infl\|sphere\|flat\|all` | 叠上旁边的形态（SURFACE 上空心的一档；all：全部形态） | Lay on a shape beside it (a hollow stop on SURFACE; all: every shape) |  |
| `layer flat NAME` | 选 FLAT 画哪张展平图 | Choose the flat map FLAT draws |  |
| `layer flat project` | 从 sphere 投影一张展平图（内侧被拉开） | Project a flat map from the sphere (the medial side is stretched) |  |
| `layer flat remove NAME` | 拿掉一张展平图 | Take a flat map off |  |
| `layer surface on\|off` | 当前层读到表面上（层的 SURFACE 开关） | Read the current layer on the surfaces (its SURFACE switch) |  |
| `map list` | 色带清单 | Colour maps |  |
| `map import FILE` | 导入色带 | Import a colour map |  |
| `map new HEX…` | 新建我的色带：从低到高的颜色 | New colour map of mine: its colours, low to high |  |
| `map edit NAME HEX…` | 改我的色带：从低到高的颜色 | Edit a colour map of mine: its colours, low to high |  |
| `map delete NAME` | 删我的色带 | Delete a colour map of mine |  |
| `clusters [N]` | CLUSTER 表 | CLUSTER table |  |
| `clusters goto K` | 跳到第 K 个团的峰值 | Go to the peak of cluster K |  |
| `clusters export FILE` | 导出 CLUSTER 表（TSV，旁边一个 JSON 记阈值和规则） | Export the CLUSTER table (TSV, with a JSON beside it for the threshold and rule) |  |

## 分割 · Segmentation

| 命令 · Command | 说明 | Help | ● |
|---|---|---|---|
| `seg load F` | 载入分割 | Load a segmentation |  |
| `seg show filled\|outline\|hidden` | 分割的三种显示 | Segmentation display |  |
| `labels` | 标签表与体积 | Label table and volumes |  |
| `label new NAME [--color HEX]` | 新标签 | New label |  |
| `label set N` | 当前标签 | Current label |  |
| `label rename N NAME` | 标签改名 | Rename a label |  |
| `label color N HEX` | 标签颜色 | Label colour |  |
| `label remove N` | 删一个标签 | Remove a label |  |
| `labeltable import F` | 导入标签表 | Import a label table |  |
| `labeltable export F` | 导出标签表 | Export the label table |  |
| `tool navigate\|brush\|adaptive\|geodesic\|grow\|shrink\|fill\|lasso` | 选工具（V B A G O I F P） | Pick a tool (V B A G O I F P) |  |
| `brush size R` | 笔的半径 | Brush radius |  |
| `brush 2d\|3d` | 笔是 2D 还是 3D | 2D or 3D brush |  |
| `brush range LO HI` | 仅画强度范围内 | Paint only within an intensity range |  |
| `brush range off` | 取消强度范围 | No intensity range |  |
| `erase on\|off` | 擦除 | Erase |  |
| `protect on\|off` | 保护其他标签 | Protect other labels |  |
| `stroke POINT… [--pane P] [--voxel]` | 一笔：沿这串点（X Y Z …）画 | One stroke along these points (X Y Z …) |  |
| `line X1 Y1 Z1 X2 Y2 Z2` | 画直线（⇧ 点） | Straight line (⇧ click) |  |
| `fill X Y Z` | 填充 | Fill |  |
| `grow\|shrink X Y Z [--steps K]` | 外推或内收 | Grow or shrink |  |
| `lasso XYZ… [--pane P] [--voxel]` | 套索：沿这串点（mm，或 --voxel 体素）在某一格里圈一圈并填满 | Lasso: round these points (mm, or --voxel) in a pane, filled |  |
| `pick X Y Z` | 吸取标签（⌥ 点） | Pick the label (⌥ click) |  |
| `interpolate` | 层间插值 | Interpolate between slices |  |
| `merge X Y Z` | 合并这块 | Merge this blob |  |
| `replace-all` | 全部替换 | Replace all |  |
| `undo` | 撤销（⌘Z） | Undo (⌘Z) |  |
| `redo` | 重做（⌘⇧Z） | Redo (⌘⇧Z) |  |

## 保存与导出 · Save and export

| 命令 · Command | 说明 | Help | ● |
|---|---|---|---|
| `save` | 存到 SaveKeep 定的位置 | Save where SaveKeep says |  |
| `save all` | 存全部有改动的文件 | Save every edited file |  |
| `save as NAME` | 另存一个名字（同一位置） | Save under another name (same place) |  |
| `unsaved` | 哪些文件有没存的改动 | Files with unsaved edits |  |
| `export nifti` | 导出 NIfTI | Export NIfTI |  |
| `export mesh glb\|obj\|stl` | 导出网格 | Export meshes |  |
| `export vdb` | 导出 OpenVDB | Export OpenVDB |  |

## 3D · 3D

| 命令 · Command | 说明 | Help | ● |
|---|---|---|---|
| `3d on\|off` | 3D 开关 | 3D on or off |  |
| `3d source seg\|image\|fs\|mesh` | 3D 来源 | 3D source |  |
| `3d camera YAW PITCH [DIST]` | 镜头（度，距离 mm） | Camera (degrees, distance in mm) |  |
| `3d turn DYAW DPITCH` | 转镜头（度） | Turn the camera (degrees) |  |
| `3d target X Y Z` | 镜头对准 | Camera target |  |
| `3d from right\|left\|front\|back\|above\|below` | 从哪面看 | Look from a side |  |
| `3d reset` | 3D 复位 | Reset 3D |  |
| `3d at U V` | 单击表面：十字线到那一点（U V 是 3D 格里的 0–1 位置） | Click the surface: crosshair there (U V: 0–1 across the 3D pane) |  |
| `3d cut off\|corner\|half\|view\|plane\|sphere [--radius R] [--keep in\|out]` | 切开 | Cut |  |
| `3d plane tilt DYAW DPITCH` | PLANE 刀倾斜 | Tilt the plane |  |
| `3d plane depth MM` | PLANE 刀深度 | Plane depth |  |
| `3d plane reset` | PLANE 刀复位 | Reset the plane |  |
| `3d look shaded\|line\|dots` | 外观 | Look |  |
| `3d light soft F gloss F` | 光 | Light |  |
| `3d light reset` | 光复位 | Reset the light |  |
| `3d opacity F [--file F] [--label N]` | 透明度 | Opacity |  |
| `3d hide N` | 藏一个标签 | Hide a label |  |
| `3d show N` | 显示一个标签 | Show a label |  |
| `3d labels all\|one` | 全部标签或一个 | All labels or one |  |
| `3d resolution full\|half` | 分辨率（同 3d detail native / 第二细的一档） | Resolution (as 3d detail native / the second finest) |  |
| `3d detail MM\|native\|auto` | 精度：3D 里一格多少毫米（最接近的一档） | Detail: millimetres per 3D cell (the nearest step) |  |
| `3d color gray\|label\|N` | IMAGE 表面的颜色：灰、标签色或第 N 层 | IMAGE surface colour: grey, the labels' or layer N |  |
| `3d draw iso\|mip\|glass` | IMAGE 来源怎么画 | How IMAGE is drawn |  |
| `3d level add V` | 多一层 LEVEL | Add a LEVEL |  |
| `3d level remove K` | 去掉一层 LEVEL | Remove a LEVEL |  |
| `3d level auto` | LEVEL 回到自动 | LEVEL back to automatic |  |
| `3d level K on\|off` | 某层 LEVEL 开关 | A LEVEL on or off |  |
| `3d level K opacity F` | 某层 LEVEL 透明度 | A LEVEL's opacity |  |
| `3d by all\|N` | 由：只画标签 N 里的（all 全部） | BY: draw only what lies in label N (all: everything) |  |
| `3d flip` | 组织是暗的一边还是亮的一边 | Tissue: darker or brighter side |  |
| `3d clean off\|largest` | 清理碎块 | Clean small pieces |  |
| `3d clean min N` | 清理小于 N 的碎块 | Clean pieces under N |  |
| `3d glass COLOR FROM TO` | 玻璃的颜色和范围 | Glass colour and range |  |
| `3d fs pial\|white\|infl\|sphere\|flat` | FreeSurfer 表面 | FreeSurfer surface |  |
| `3d fs morph T` | 表面形态停在中间（0–4） | Surface between shapes (0–4) |  |
| `3d fs color curv\|thick\|annot` | 表面着色 | Surface colouring |  |
| `3d fs annot on\|off` | 分区颜色 | Parcellation colours |  |
| `3d shapes on\|off` | 各形态并排 | Shapes side by side |  |
| `3d hemi lh\|rh\|both` | 看哪个半球 | Which hemisphere |  |
| `3d paint depth skin\|ball` | 在 3D 里画分割的深度 | Paint depth in 3D |  |
| `3d lasso through first\|all` | 3D 套索穿透 | 3D lasso through |  |
| `3d topology` | 拓扑检查 | Topology check |  |
| `3d topology next` | 下一处拓扑问题 | Next topology issue |  |
| `3d topology clear` | 清掉拓扑标记 | Clear topology marks |  |
| `roi stroke VERTEX… --surface lh\|rh [--erase]` | 在表面上画 ROI（顶点号） | Draw a surface ROI (vertex ids) |  |
| `roi fill\|line` | ROI 填充或画线 | ROI fill or line |  |
| `roi motion off\|pen\|on` | ROI 的动 | ROI motion |  |
| `roi stats` | ROI 统计：CAPT / ABOVE | ROI stats: CAPT / ABOVE |  |
| `roi select K` | 选中某个表面 ROI | Select a surface ROI |  |
| `roi from-region` | 指针下的分区做成 ROI | Region under the pointer as ROI |  |
| `roi from-cluster K` | 团做成 ROI | Cluster as ROI |  |
| `roi table [--of N]` | 按标签的 ROI 表：体积和均值（N 0 是影像，k 是第 k 层） | ROI table by label: volume and mean (N 0 is the image, k layer k) |  |
| `roi table of N` | ROI 页看哪个来源的均值 | Which source the ROI page shows |  |
| `roi table filter [TEXT…]` | ROI 页按名字或编号筛选（不写就清掉） | Filter the ROI page by name or number (none clears it) |  |
| `roi table goto ID` | 跳到标签 ID 的中心 | Go to label ID's centre |  |
| `roi table export FILE` | 导出 ROI 表（所有来源，TSV + JSON） | Export the ROI table (every source, TSV + JSON) |  |

## 皮层分层 · Cortical layers

| 命令 · Command | 说明 | Help | ● |
|---|---|---|---|
| `cortex on\|off` | 分层开关 | Layers on or off |  |
| `cortex from SEG` | 用哪个分割 | Which segmentation |  |
| `cortex labels N…` | 哪些标签 | Which labels |  |
| `cortex equivolume\|equidistant` | 分层方法 | Layering method |  |
| `cortex layers N` | 几层 | How many layers |  |
| `depth [--radius 3\|5\|10]` | 深度剖面 | Depth profile |  |
| `depth export FILE` | 导出深度剖面 CSV + JSON | Export the depth profile (CSV + JSON) |  |

## 4D · 4D

| 命令 · Command | 说明 | Help | ● |
|---|---|---|---|
| `frame N` | 去第 N 帧 | Go to frame N |  |
| `frame next\|prev` | 下一帧或上一帧 | Next or previous frame |  |
| `play` | 播放 | Play |  |
| `pause` | 暂停 | Pause |  |
| `underlay frame\|mean\|tsnr\|sample-mean\|sbref` | MEAN ▾：底图用什么 | MEAN ▾: what the underlay is |  |
| `sample add\|remove N…` | 采样帧 | Sample frames |  |
| `sample list` | 采样帧清单 | Sample frames list |  |
| `course [X Y Z]` | COURSE：体素的时间曲线、均值、tSNR | COURSE: a voxel's time course, mean, tSNR |  |
| `drawer grid\|trace\|carpet\|insta\|close` | 时间抽屉 | Time drawer |  |
| `drawer grid 1\|3\|5` | 抽屉网格大小 | Drawer grid size |  |
| `drawer frame N` | 抽屉里点一帧 | Pick a frame in the drawer |  |
| `trace` | β、R²、条件（有 events.tsv 时） | β, R², conditions (with events.tsv) |  |
| `carpet` | CARPET 下面的 DVARS 和 FD，每帧一行 | DVARS and FD under CARPET, a line per frame |  |
| `carpet export FILE` | 导出 DVARS / FD 表 | Export the DVARS / FD table |  |
| `insta seed X Y Z` | InstaCorr 种子 | InstaCorr seed |  |
| `insta run next` | InstaCorr 换下一个 run | InstaCorr from the next run |  |
| `insta off` | 关掉 InstaCorr | InstaCorr off |  |
| `insta clean on\|off` | InstaCorr 清理（全脑信号、带通、运动一起开关） | InstaCorr cleaning (global, band and motion together) |  |
| `insta clean gs\|band\|motion on\|off` | InstaCorr 的一种清理 | One InstaCorr cleaning |  |
| `insta radius MM` | InstaCorr 种子半径 | InstaCorr seed radius |  |
| `coverage on\|off` | 功能像覆盖 | Functional coverage |  |
| `segment-mode on\|off` | 画分割模式 | Segmentation mode |  |
| `depth4d radius 6\|10\|15` | 4D 深度剖面的半径（毫米） | The 4D depth profile's radius (mm) |  |
| `depth4d export FILE` | 导出 4D 深度剖面 | Export the 4D depth profile |  |
| `fourd export FILE` | 导出 4D 表 | Export the 4D table |  |

## 比较 · Compare

| 命令 · Command | 说明 | Help | ● |
|---|---|---|---|
| `pair FILE` | 两张图并排 | Two images side by side |  |
| `pair off` | 取消并排 | End the pair |  |
| `compare subjects [KIND]` | 所有被试并排 | Every subject side by side |  |
| `compare off` | 关掉被试并排 | Close the subjects grid |  |
| `compare side K` | 被试并排时左右换边 | Swap sides in the subjects grid |  |
| `image-under F` | 网格下面垫一张影像 | An image under the grid |  |

## 记录板 · Notes

| 命令 · Command | 说明 | Help | ● |
|---|---|---|---|
| `notes` | 列出记录 | List notes |  |
| `note add TEXT…` | 在十字线处写一条 | Write a note at the crosshair |  |
| `note go K` | 跳回某条记录 | Go to a note |  |
| `note resolve K` | 标为解决 | Mark resolved |  |

## 脑区与图谱 · Regions and atlases

| 命令 · Command | 说明 | Help | ● |
|---|---|---|---|
| `region [X Y Z]` | 脑区名、概率、各图谱来源 | Region name, probability, atlas sources |  |
| `region find NAME… [--go]` | 按名字找脑区 | Find a region by name |  |
| `region threshold P` | 概率门槛（0–1，或百分数） | Probability threshold (0–1, or a percentage) |  |
| `region copy-to-seg` | 指针下的脑区复制进分割 | Copy the region into the segmentation |  |
| `pointer on\|off` | 脑区指针常开 | Region pointer on or off |  |
| `atlas list` | 图谱 | Atlases |  |
| `atlas get NAME` | 下载标准图谱 | Download a standard atlas | ● |
| `atlas take-out N` | 从图谱组里拿出 | Take out of the atlas group |  |
| `atlas put-back N` | 放回图谱组 | Put back into the atlas group |  |
| `atlas move N before M` | 图谱组排序 | Reorder the atlas group |  |
| `atlas as-seg N` | 把图谱当分割打开 | Open an atlas as segmentation |  |
| `atlas paths add DIR` | 设置里加图谱路径 | Add an atlas path in Settings | ● |
| `atlas names N FILE` | 给第 N 个图谱一张名字表 | A name table for atlas N |  |

## 分享与协作 · Sharing

| 命令 · Command | 说明 | Help | ● |
|---|---|---|---|
| `collab on\|off` | 协作开关 | Collaboration on or off | ● |
| `share start file\|subject\|workspace\|folder` | 本机分享 | Share from this machine | ● |
| `share stop` | 停止分享 | Stop sharing |  |
| `share leave` | 离开分享 | Leave the share |  |
| `share save-copy` | 存一份对方的 | Save a copy of theirs |  |
| `members` | 成员与角色 | Members and roles |  |
| `role NAME follow\|view\|comment\|edit` | 改角色 | Change a role | ● |
| `kick NAME` | 请人走 | Ask someone to leave | ● |
| `nearby` | 附近的人 | People nearby |  |
| `nearby on\|off` | 听不听局域网里的分享 | Listen for shares on the local network |  |
| `knock NAME` | 敲门 | Knock | ● |
| `join URL` | 连服务器 | Join a server | ● |
| `follow back` | 回到分享者（F） | Back to the sharer (F) |  |
| `follow NAME` | 跟随某人 | Follow someone |  |
| `follow off` | 不跟随 | Stop following |  |
| `conflicts` | 冲突 | Conflicts |  |
| `conflict next\|mine\|theirs` | 下一处冲突；用我的或对方的 | Next conflict; keep mine or theirs |  |
| `devices` | 认得的设备与服务器 | Known devices and servers |  |
| `devices code` | 我的码 | My code |  |
| `device forget NAME` | 忘掉设备 | Forget a device |  |
| `server forget NAME` | 忘掉服务器 | Forget a server |  |
| `server key accept\|refuse` | 服务器钥匙变了：认或不认 | Server key changed: accept or refuse | ● |

## 设置 · Settings

| 命令 · Command | 说明 | Help | ● |
|---|---|---|---|
| `lang zh\|en` | 界面语言 | Interface language |  |
| `motion off\|light\|full` | 动效 | Motion |  |
| `ring list` | 快捷环 | Quick ring |  |
| `ring set SLOT CODE` | 快捷环的一格 | A quick ring slot |  |
| `pin add\|remove CODE` | 钉住的选项 | Pinned options |  |
| `column rail\|full` | 右栏收起或展开 | Right column folded or full |  |
| `home` | 回到起始页 | Back to the start page |  |

## 计算 · Compute

| 命令 · Command | 说明 | Help | ● |
|---|---|---|---|
| `compute on\|off` | 启用计算单元 | Compute unit on or off |  |
| `compute open\|close` | 计算窗口 | Compute window |  |
| `compute install` | 装计算环境（约 2 GB） | Install the environment (about 2 GB) | ● |
| `compute update` | 更新计算环境 | Update the environment | ● |
| `compute remove-env` | 删掉计算环境 | Remove the environment | ● |
| `compute rollback` | 退回上一版计算环境 | Roll the environment back | ● |
| `data check` | DATA：BIDS 缺的字段 | DATA: missing BIDS fields |  |
| `data fix FIELD VALUE… [--all]` | 补 BIDS 字段（--all 给所有缺它的被试，不然只给第一个） | Fill a BIDS field (--all: every subject lacking it, else the first) |  |
| `proc subjects SUB…` | PROC 选被试 | PROC subjects |  |
| `proc set KEY VALUE` | PROC 设一项 | Set a PROC option |  |
| `proc import CMD…` | 粘贴一条 ffs_autoproc 命令 | Paste an ffs_autoproc command |  |
| `proc run` | 跑 PROC | Run PROC | ● |
| `proc stop` | 停 PROC | Stop PROC |  |
| `proc save` | 存配方 | Save the recipe |  |
| `proc recipe NAME` | 换配方 | Switch recipe |  |
| `proc version file\|latest` | 用文件里的版本或最新 | Version from the file or latest |  |
| `proc qc [SUB]` | ffs 的 QC：标了 WARN 的和每阶段一个数（给 SUB 列全部指标和图） | ffs's QC: its WARNs and one number per stage (SUB: every metric and figure) |  |
| `proc qc show SUB N` | 把 SUB 的第 N 张 QC 图铺在视图上 | Fill the views with SUB's QC figure N |  |
| `proc qc close` | 收起 QC 图 | Put the QC figure away |  |
| `tools list [VERB]` | TOOLS：ffs 命令 | TOOLS: ffs commands |  |
| `tools run CMD…` | 跑一个 ffs 命令 | Run an ffs command | ● |
| `tools set CMD FLAG VALUE…` | TOOLS 里某个命令的选项 | An option of a TOOLS command |  |
| `tools stop` | 停 TOOLS | Stop TOOLS |  |
| `tools refresh` | 刷新 TOOLS | Refresh TOOLS |  |
| `runs` | 运行记录 | Runs |  |
| `runs compare A B [--step K]` | 两次运行逐阶段比较 | Compare two runs step by step |  |
| `runs export FILE` | 导出比较 | Export the comparison |  |

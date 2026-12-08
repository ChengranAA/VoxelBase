//! Every operation of the app, as one table (board Ctl 02′, G1–G2).
//!
//! Each [`Verb`] is one thing a person can do in VoxelBase. The window and
//! `voxelbase ctl` both reach it through the same [`Action`]: the window
//! builds one when a button is pressed, `ctl` parses one from its words,
//! and the shell carries it out in a single exhaustive `match` over
//! [`Verb`]. A new operation is therefore a new line in the table below,
//! which forces three things at once:
//!
//! - its words and help in both languages (the macro has no other form);
//! - an arm in the shell's `perform` (the `match` has no wildcard);
//! - a line in `docs/CTL.md`, which is generated from this table
//!   (`cargo run -p vb-app --example ctl_doc`) and compared by a test.
//!
//! Patterns are the command's own usage line: `literal` words, `a|b`
//! choices, `UPPER` values, `UPPER…` for the rest of the words, `[...]`
//! for optional parts and `--flag [VALUE]` flags anywhere on the line.
//! The parser reads the same pattern, so the help and the parser cannot
//! drift apart. Verbs marked `!` need a person to agree in the app first
//! (board Ctl R8).

use std::fmt;

/// One line of the table.
#[derive(Debug, Clone, Copy)]
pub struct Spec {
    pub group: Group,
    pub pattern: &'static str,
    pub zh: &'static str,
    pub en: &'static str,
    /// Sends something off this machine, downloads, or lets someone in:
    /// a person agrees in the app first (R8).
    pub consent: bool,
}

macro_rules! verbs {
    ($( $g:ident $gzh:literal $gen:literal {
        $( $v:ident $c:tt $pat:literal, $zh:literal, $en:literal; )*
    } )*) => {
        /// The table's sections (the manual's chapters).
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
        pub enum Group { $($g),* }

        impl Group {
            pub const ALL: &'static [Group] = &[$(Group::$g),*];
            pub fn zh(self) -> &'static str {
                match self { $(Group::$g => $gzh),* }
            }
            pub fn en(self) -> &'static str {
                match self { $(Group::$g => $gen),* }
            }
        }

        /// Every operation of the app.
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
        pub enum Verb { $($($v),*),* }

        impl Verb {
            /// In table order.
            pub const ALL: &'static [Verb] = &[$($(Verb::$v),*),*];
            pub fn spec(self) -> Spec {
                match self {
                    $($(Verb::$v => Spec {
                        group: Group::$g,
                        pattern: $pat,
                        zh: $zh,
                        en: $en,
                        consent: verbs!(@consent $c),
                    }),*),*
                }
            }
        }
    };
    (@consent =) => { false };
    (@consent !) => { true };
}

verbs! {
    Session "会话" "Session" {
        Help = "help [CMD…]", "说明和例子；不带参数时列出全部命令", "Help and examples; all commands without an argument";
        Version = "version", "App 和协议版本", "App and protocol version";
        Commands = "commands [--group G]", "⌘K 里的全部命令和它们的代号", "Every ⌘K command with its code";
        Do = "do CODE", "执行一条 ⌘K 命令，和在 ⌘K 里选它一样", "Run a ⌘K command, as if picked in ⌘K";
        Status = "status", "现在的一切：文件、尺寸、十字线、布局、工具、图层、3D、帧", "Everything now: file, size, crosshair, layout, tool, layers, 3D, frame";
        Wait = "wait [--for convert|load|clusters]", "等到画面停稳，或某件事做完", "Wait until the screen settles, or a job is done";
        Watch = "watch", "一行一个事件往外流：十字线动了、换文件、保存……", "Stream events, one per line: crosshair moved, file changed, saved…";
        Run = "run FILE", "一个文件里一行一条命令，每行等上一行做完（加载完）再走，出错就停", "Run a file of commands, one per line, each once the one before is done (loaded); stop at the first error";
        Quit = "quit", "退出（⌘Q）；有没存的改动时和手动一样先问", "Quit (⌘Q); asks first about unsaved edits, as by hand";
    }
    Input "输入（测试用）" "Input (for tests)" {
        InputMove = "input move X Y [--held] [--right] [--mods M]", "指针移到窗口里 X Y（逻辑像素；--held 按着左键，加 --right 是右键）", "Move the pointer to X Y in the window (logical pixels; --held: left button down, with --right the right one)";
        InputClick = "input click X Y [--right] [--double] [--mods M]", "在 X Y 点一下（--mods shift+ctrl+alt+cmd）", "Click at X Y (--mods shift+ctrl+alt+cmd)";
        InputDown = "input down X Y [--right] [--mods M]", "在 X Y 按下鼠标", "Press the mouse button at X Y";
        InputUp = "input up X Y [--right] [--mods M]", "在 X Y 松开鼠标", "Release the mouse button at X Y";
        InputWheel = "input wheel X Y N [--mods M]", "在 X Y 滚 N 格（正数向上）", "Scroll N steps at X Y (positive: up)";
        InputKey = "input key K", "按一个键（escape、ctrl-z、cmd-k、shift-a……）", "Press a key (escape, ctrl-z, cmd-k, shift-a…)";
        InputType = "input type TEXT…", "打字，像在键盘上敲进当前输入框", "Type text into the focused field, as on the keyboard";
        WindowSize = "window size W H", "窗口大小（逻辑像素）", "Window size (logical pixels)";
    }
    Files "打开与文件" "Open and files" {
        Open = "open PATH [--labels F] [--overlay F]… [--mesh F]", "打开文件、文件夹或被试名；等转换完", "Open a file, folder or subject; waits for conversion";
        FolderAdd = "folder add PATH", "侧栏多一个文件夹", "Add a folder to the sidebar";
        FolderUnload = "folder unload [PATH]", "从侧栏拿掉文件夹", "Take a folder off the sidebar";
        FolderRescan = "folder rescan", "重新扫一遍文件夹", "Scan the folder again";
        Files = "files [--filter TEXT]", "当前文件夹的文件，一行一个，带进度", "Files of the folder, one per line, with progress";
        Subjects = "subjects", "当前文件夹的被试", "Subjects of the folder";
        Image = "image next|prev", "换影像", "Next or previous image";
        Subject = "subject next|prev [--underlay-only]", "换被试（带着图层）", "Next or previous subject (with the layers)";
        Recent = "recent", "起始页的最近", "The start page's recent list";
        RecentForget = "recent forget N [--folder]", "从最近里去掉", "Forget an entry of the recent list";
        BlockKeep = "block keep", "留下工作区的块", "Keep the workspace block";
        BlockList = "block list", "列出工作区的块", "List the workspace blocks";
        BlockGo = "block go N", "去某一块", "Go to a block";
        BlockClose = "block close N", "关掉某一块", "Close a block";
        BlockDup = "block dup", "复制当前块（⌘D）", "Duplicate the block (⌘D)";
        BlockRename = "block rename N NAME", "块改名", "Rename a block";
        Browse = "browse keep|off", "浏览位留下或收起", "Keep or fold the browse slot";
        FileKind = "file kind image|labels|rgb", "FILE 页的 OPEN AS：按影像、标签还是 RGB 读这个文件", "FILE page OPEN AS: read the file as an image, labels or RGB";
        FileInfo = "file info F", "文件名片：大小、体素、扫描参数", "File card: size, voxels, scan parameters";
        FileReveal = "file reveal F", "在 Finder 或文件夹中显示", "Show in Finder or the folder";
        Page = "page NAME|close", "打开检查栏的一页（layers、tool、3d、notes、file……），或收起", "Open an inspector page (layers, tool, 3d, notes, file…) or close it";
        Header = "header", "FILE 页：格式、矩阵、方向、缩放、空间、采集参数、来源（不含病人信息）", "FILE page: format, matrix, orientation, scaling, space, acquisition, origin (no patient data)";
        FilesSelect = "files select F…", "选几个文件", "Pick files";
        FilesSelectAll = "files select all", "选中列表里的全部（⌘A）", "Pick every listed file (⌘A)";
        FilesPlace = "files place [--to on-screen]", "把选中的放上台（↵）", "Put the picked files on screen (↵)";
        SegChoose = "seg choose F|none", "打开影像时用哪个分割", "Which segmentation opens with the image";
    }
    View "看切片" "Slices" {
        Crosshair = "crosshair X Y Z [--voxel]", "十字线到某点（mm，或体素）", "Crosshair to a point (mm, or voxels)";
        Step = "step DX DY DZ", "十字线按体素走", "Move the crosshair by voxels";
        Slice = "slice N [--pane P]", "翻层", "Page slices";
        SliceGo = "slice go K [--pane P]", "跳到某一层（邻层条上点一层）", "Jump to a slice (as in the strip)";
        Zoom = "zoom F [--pane P]", "缩放", "Zoom";
        Pan = "pan DX DY [--pane P]", "平移", "Pan";
        ViewReset = "view reset", "复位视图（0）", "Reset the view (0)";
        Layout = "layout single|quad|main|montage|pair", "布局", "Layout";
        PaneMain = "pane main ax|cor|sag|3d", "换主视图", "Which view is the main one";
        MontageStep = "montage step N", "胶片层距", "Montage slice spacing";
        MontageColumns = "montage columns N", "胶片几列", "Montage columns";
        Strip = "strip on|off", "邻层条", "Neighbour strip";
        Grid = "grid on|off", "体素网格线", "Voxel grid lines";
        ObliqueTilt = "oblique tilt yaw|pitch DEG [--pane P]", "斜切：绕竖轴（yaw）或横轴（pitch）转几度", "Tilt the cut: about the vertical (yaw) or horizontal (pitch) axis, in degrees";
        ObliqueReset = "oblique reset", "斜切复位", "Reset the tilt";
        Colormap = "colormap gray|hot", "底图色图", "Underlay colour map";
        Space = "space mni|tal|native", "读数的坐标空间", "Coordinate space of the readout";
        PairLink = "pair link on|off", "并排时两边联动", "Link the two sides of a pair";
    }
    Read "读数与窗宽" "Readout and window" {
        Value = "value [X Y Z]", "底图、标签、每个图层、DEPTH、REGION 的值", "Values of underlay, label, each layer, DEPTH, REGION";
        Window = "window LO HI [--layer N]", "窗宽窗位（可给某一层）", "Window (or a layer's window)";
        WindowAuto = "window auto [--layer N]", "窗宽回到自动", "Window back to automatic";
        Histogram = "histogram [--bins N]", "WINDOW 背后的直方图", "Histogram behind WINDOW";
        Shot = "shot FILE [--device] [--pane P] [--size WxH] [--3d]", "截整窗成 PNG，画面停稳后才拍；--device 按屏幕的实际像素（--pane、--size、--3d 还没接）", "Screenshot the window as PNG once the screen settles; --device in the display's own pixels (--pane, --size, --3d not yet)";
        Copy = "copy", "把一行读数复制到剪贴板（⌘C）", "Copy the readout line (⌘C)";
    }
    Layers "图层" "Layers" {
        LayerList = "layer list", "现在的图层", "The layers now";
        LayerCandidates = "layer candidates", "可叠上的清单", "What can be laid on";
        LayerAdd = "layer add F", "叠上文件", "Lay a file on";
        LayerLay = "layer lay CANDIDATE", "叠上候选", "Lay a candidate on";
        LayerRemove = "layer remove N", "卸下图层", "Take a layer off";
        LayerShowHide = "layer show|hide N", "显示或隐藏图层（N 可以是 all）", "Show or hide a layer (N may be all)";
        LayerCurrent = "layer current N", "当前层", "Make a layer current";
        LayerMove = "layer move N up|down", "图层上下移", "Move a layer up or down";
        LayerMoveTo = "layer move N to K", "图层移到第 K 位", "Move a layer to place K";
        LayerUnder = "layer under N", "当底图", "Make a layer the underlay";
        LayerTakeUnder = "layer take-under", "拿走网格下面垫的影像", "Take away the image under the grid";
        LayerFrame = "layer frame N K", "多帧图层换帧", "Frame of a multi-frame layer";
        LayerSetThreshold = "layer set N threshold V", "阈值（和输入框同样写法，如 3.1、\"p .001\"）", "Threshold (as typed in the field, e.g. 3.1, \"p .001\")";
        LayerSetBy = "layer set N by z|p|q", "阈值按什么", "Threshold by z, p or q";
        LayerSetRange = "layer set N range auto|sym", "色带范围", "Colour range";
        LayerSetRangeFixed = "layer set N range fixed LO HI", "固定色带范围", "Fixed colour range";
        LayerSetEdge = "layer set N edge hard|linear|quad", "边缘", "Edge";
        LayerSetOutline = "layer set N outline on|off", "描边", "Outline";
        LayerSetMin = "layer set N min V", "最小值", "Minimum";
        LayerSetGrid = "layer set N grid block|smooth|auto", "插值", "Interpolation";
        LayerSetJoin = "layer set N join 6|18|26", "团怎么连：共面 6、共边 18、共角 26（默认，同 FSL）", "How clusters join: faces 6, edges 18, corners 26 (default, as FSL)";
        LayerSetSign = "layer set N sign ±|+|−", "正负号", "Sign";
        LayerSetMap = "layer set N map NAME [--reverse] [--bands K] [--opacity F]", "色带", "Colour map";
        LayerHangOn = "layer hang N on M [--cut] [--limit]", "按另一张图切（挂层）", "Cut by another image (hang)";
        LayerUnhang = "layer unhang N", "取消挂层", "Unhang";
        LayerAnyway = "layer anyway N", "不同空间时仍然叠上", "Lay on anyway, across spaces";
        LayerShape = "layer shape pial|white|infl|sphere|flat|all", "叠上旁边的形态（SURFACE 上空心的一档；all：全部形态）", "Lay on a shape beside it (a hollow stop on SURFACE; all: every shape)";
        LayerFlat = "layer flat NAME", "选 FLAT 画哪张展平图", "Choose the flat map FLAT draws";
        LayerFlatProject = "layer flat project", "从 sphere 投影一张展平图（内侧被拉开）", "Project a flat map from the sphere (the medial side is stretched)";
        LayerFlatRemove = "layer flat remove NAME", "拿掉一张展平图", "Take a flat map off";
        LayerSurface = "layer surface on|off", "当前层读到表面上（层的 SURFACE 开关）", "Read the current layer on the surfaces (its SURFACE switch)";
        MapList = "map list", "色带清单", "Colour maps";
        MapImport = "map import FILE", "导入色带", "Import a colour map";
        MapNew = "map new HEX…", "新建我的色带：从低到高的颜色", "New colour map of mine: its colours, low to high";
        MapEdit = "map edit NAME HEX…", "改我的色带：从低到高的颜色", "Edit a colour map of mine: its colours, low to high";
        MapDelete = "map delete NAME", "删我的色带", "Delete a colour map of mine";
        Clusters = "clusters [N]", "CLUSTER 表", "CLUSTER table";
        ClustersGoto = "clusters goto K", "跳到第 K 个团的峰值", "Go to the peak of cluster K";
        ClustersExport = "clusters export FILE", "导出 CLUSTER 表（TSV，旁边一个 JSON 记阈值和规则）", "Export the CLUSTER table (TSV, with a JSON beside it for the threshold and rule)";
    }
    Seg "分割" "Segmentation" {
        SegLoad = "seg load F", "载入分割", "Load a segmentation";
        SegShow = "seg show filled|outline|hidden", "分割的三种显示", "Segmentation display";
        Labels = "labels", "标签表与体积", "Label table and volumes";
        LabelNew = "label new NAME [--color HEX]", "新标签", "New label";
        LabelSet = "label set N", "当前标签", "Current label";
        LabelRename = "label rename N NAME", "标签改名", "Rename a label";
        LabelColor = "label color N HEX", "标签颜色", "Label colour";
        LabelRemove = "label remove N", "删一个标签", "Remove a label";
        LabeltableImport = "labeltable import F", "导入标签表", "Import a label table";
        LabeltableExport = "labeltable export F", "导出标签表", "Export the label table";
        Tool = "tool navigate|brush|adaptive|geodesic|grow|shrink|fill|lasso", "选工具（V B A G O I F P）", "Pick a tool (V B A G O I F P)";
        BrushSize = "brush size R", "笔的半径", "Brush radius";
        BrushDim = "brush 2d|3d", "笔是 2D 还是 3D", "2D or 3D brush";
        BrushRange = "brush range LO HI", "仅画强度范围内", "Paint only within an intensity range";
        BrushRangeOff = "brush range off", "取消强度范围", "No intensity range";
        Erase = "erase on|off", "擦除", "Erase";
        Protect = "protect on|off", "保护其他标签", "Protect other labels";
        Stroke = "stroke POINT… [--pane P] [--voxel]", "一笔：沿这串点（X Y Z …）画", "One stroke along these points (X Y Z …)";
        Line = "line X1 Y1 Z1 X2 Y2 Z2", "画直线（⇧ 点）", "Straight line (⇧ click)";
        Fill = "fill X Y Z", "填充", "Fill";
        GrowShrink = "grow|shrink X Y Z [--steps K]", "外推或内收", "Grow or shrink";
        Lasso = "lasso XYZ… [--pane P] [--voxel]", "套索：沿这串点（mm，或 --voxel 体素）在某一格里圈一圈并填满", "Lasso: round these points (mm, or --voxel) in a pane, filled";
        Pick = "pick X Y Z", "吸取标签（⌥ 点）", "Pick the label (⌥ click)";
        Interpolate = "interpolate", "层间插值", "Interpolate between slices";
        Merge = "merge X Y Z", "合并这块", "Merge this blob";
        ReplaceAll = "replace-all", "全部替换", "Replace all";
        Undo = "undo", "撤销（⌘Z）", "Undo (⌘Z)";
        Redo = "redo", "重做（⌘⇧Z）", "Redo (⌘⇧Z)";
    }
    Save "保存与导出" "Save and export" {
        Save = "save", "存到 SaveKeep 定的位置", "Save where SaveKeep says";
        SaveAll = "save all", "存全部有改动的文件", "Save every edited file";
        SaveAs = "save as NAME", "另存一个名字（同一位置）", "Save under another name (same place)";
        Unsaved = "unsaved", "哪些文件有没存的改动", "Files with unsaved edits";
        ExportNifti = "export nifti", "导出 NIfTI", "Export NIfTI";
        ExportMesh = "export mesh glb|obj|stl", "导出网格", "Export meshes";
        ExportVdb = "export vdb", "导出 OpenVDB", "Export OpenVDB";
    }
    ThreeD "3D" "3D" {
        D3OnOff = "3d on|off", "3D 开关", "3D on or off";
        D3Source = "3d source seg|image|fs|mesh", "3D 来源", "3D source";
        D3Camera = "3d camera YAW PITCH [DIST]", "镜头（度，距离 mm）", "Camera (degrees, distance in mm)";
        D3Turn = "3d turn DYAW DPITCH", "转镜头（度）", "Turn the camera (degrees)";
        D3Target = "3d target X Y Z", "镜头对准", "Camera target";
        D3From = "3d from right|left|front|back|above|below", "从哪面看", "Look from a side";
        D3Reset = "3d reset", "3D 复位", "Reset 3D";
        D3At = "3d at U V", "单击表面：十字线到那一点（U V 是 3D 格里的 0–1 位置）", "Click the surface: crosshair there (U V: 0–1 across the 3D pane)";
        D3Cut = "3d cut off|corner|half|view|plane|sphere [--radius R] [--keep in|out]", "切开", "Cut";
        D3PlaneTilt = "3d plane tilt DYAW DPITCH", "PLANE 刀倾斜", "Tilt the plane";
        D3PlaneDepth = "3d plane depth MM", "PLANE 刀深度", "Plane depth";
        D3PlaneReset = "3d plane reset", "PLANE 刀复位", "Reset the plane";
        D3Look = "3d look shaded|line|dots", "外观", "Look";
        D3LightSoftGloss = "3d light soft F gloss F", "光", "Light";
        D3LightReset = "3d light reset", "光复位", "Reset the light";
        D3Opacity = "3d opacity F [--file F] [--label N]", "透明度", "Opacity";
        D3Hide = "3d hide N", "藏一个标签", "Hide a label";
        D3Show = "3d show N", "显示一个标签", "Show a label";
        D3Labels = "3d labels all|one", "全部标签或一个", "All labels or one";
        D3Resolution = "3d resolution full|half", "分辨率（同 3d detail native / 第二细的一档）", "Resolution (as 3d detail native / the second finest)";
        D3Detail = "3d detail MM|native|auto", "精度：3D 里一格多少毫米（最接近的一档）", "Detail: millimetres per 3D cell (the nearest step)";
        D3Color = "3d color gray|label|N", "IMAGE 表面的颜色：灰、标签色或第 N 层", "IMAGE surface colour: grey, the labels' or layer N";
        D3Draw = "3d draw iso|mip|glass", "IMAGE 来源怎么画", "How IMAGE is drawn";
        D3LevelAdd = "3d level add V", "多一层 LEVEL", "Add a LEVEL";
        D3LevelRemove = "3d level remove K", "去掉一层 LEVEL", "Remove a LEVEL";
        D3LevelAuto = "3d level auto", "LEVEL 回到自动", "LEVEL back to automatic";
        D3LevelOnOff = "3d level K on|off", "某层 LEVEL 开关", "A LEVEL on or off";
        D3LevelOpacity = "3d level K opacity F", "某层 LEVEL 透明度", "A LEVEL's opacity";
        D3By = "3d by all|N", "由：只画标签 N 里的（all 全部）", "BY: draw only what lies in label N (all: everything)";
        D3Flip = "3d flip", "组织是暗的一边还是亮的一边", "Tissue: darker or brighter side";
        D3Clean = "3d clean off|largest", "清理碎块", "Clean small pieces";
        D3CleanMin = "3d clean min N", "清理小于 N 的碎块", "Clean pieces under N";
        D3Glass = "3d glass COLOR FROM TO", "玻璃的颜色和范围", "Glass colour and range";
        D3Fs = "3d fs pial|white|infl|sphere|flat", "FreeSurfer 表面", "FreeSurfer surface";
        D3FsMorph = "3d fs morph T", "表面形态停在中间（0–4）", "Surface between shapes (0–4)";
        D3FsColor = "3d fs color curv|thick|annot", "表面着色", "Surface colouring";
        D3FsAnnot = "3d fs annot on|off", "分区颜色", "Parcellation colours";
        D3Shapes = "3d shapes on|off", "各形态并排", "Shapes side by side";
        D3Hemi = "3d hemi lh|rh|both", "看哪个半球", "Which hemisphere";
        D3PaintDepth = "3d paint depth skin|ball", "在 3D 里画分割的深度", "Paint depth in 3D";
        D3LassoThrough = "3d lasso through first|all", "3D 套索穿透", "3D lasso through";
        D3Topology = "3d topology", "拓扑检查", "Topology check";
        D3TopologyNext = "3d topology next", "下一处拓扑问题", "Next topology issue";
        D3TopologyClear = "3d topology clear", "清掉拓扑标记", "Clear topology marks";
        RoiStroke = "roi stroke VERTEX… --surface lh|rh [--erase]", "在表面上画 ROI（顶点号）", "Draw a surface ROI (vertex ids)";
        RoiFillLine = "roi fill|line", "ROI 填充或画线", "ROI fill or line";
        RoiMotion = "roi motion off|pen|on", "ROI 的动", "ROI motion";
        RoiStats = "roi stats", "ROI 统计：CAPT / ABOVE", "ROI stats: CAPT / ABOVE";
        RoiSelect = "roi select K", "选中某个表面 ROI", "Select a surface ROI";
        RoiFromRegion = "roi from-region", "指针下的分区做成 ROI", "Region under the pointer as ROI";
        RoiFromCluster = "roi from-cluster K", "团做成 ROI", "Cluster as ROI";
        RoiTable = "roi table [--of N]", "按标签的 ROI 表：体积和均值（N 0 是影像，k 是第 k 层）", "ROI table by label: volume and mean (N 0 is the image, k layer k)";
        RoiTableOf = "roi table of N", "ROI 页看哪个来源的均值", "Which source the ROI page shows";
        RoiTableFilter = "roi table filter [TEXT…]", "ROI 页按名字或编号筛选（不写就清掉）", "Filter the ROI page by name or number (none clears it)";
        RoiTableGoto = "roi table goto ID", "跳到标签 ID 的中心", "Go to label ID's centre";
        RoiTableExport = "roi table export FILE", "导出 ROI 表（所有来源，TSV + JSON）", "Export the ROI table (every source, TSV + JSON)";
    }
    Cortex "皮层分层" "Cortical layers" {
        Cortex = "cortex on|off", "分层开关", "Layers on or off";
        CortexFrom = "cortex from SEG", "用哪个分割", "Which segmentation";
        CortexLabels = "cortex labels N…", "哪些标签", "Which labels";
        CortexEquivolume = "cortex equivolume|equidistant", "分层方法", "Layering method";
        CortexLayers = "cortex layers N", "几层", "How many layers";
        Depth = "depth [--radius 3|5|10]", "深度剖面", "Depth profile";
        DepthExport = "depth export FILE", "导出深度剖面 CSV + JSON", "Export the depth profile (CSV + JSON)";
    }
    FourD "4D" "4D" {
        Frame = "frame N", "去第 N 帧", "Go to frame N";
        FrameStep = "frame next|prev", "下一帧或上一帧", "Next or previous frame";
        Play = "play", "播放", "Play";
        Pause = "pause", "暂停", "Pause";
        Underlay = "underlay frame|mean|tsnr|sample-mean|sbref", "MEAN ▾：底图用什么", "MEAN ▾: what the underlay is";
        Sample = "sample add|remove N…", "采样帧", "Sample frames";
        SampleList = "sample list", "采样帧清单", "Sample frames list";
        Course = "course [X Y Z]", "COURSE：体素的时间曲线、均值、tSNR", "COURSE: a voxel's time course, mean, tSNR";
        Drawer = "drawer grid|trace|carpet|insta|close", "时间抽屉", "Time drawer";
        DrawerGrid = "drawer grid 1|3|5", "抽屉网格大小", "Drawer grid size";
        DrawerFrame = "drawer frame N", "抽屉里点一帧", "Pick a frame in the drawer";
        Trace = "trace", "β、R²、条件（有 events.tsv 时）", "β, R², conditions (with events.tsv)";
        Carpet = "carpet", "CARPET 下面的 DVARS 和 FD，每帧一行", "DVARS and FD under CARPET, a line per frame";
        CarpetExport = "carpet export FILE", "导出 DVARS / FD 表", "Export the DVARS / FD table";
        InstaSeed = "insta seed X Y Z", "InstaCorr 种子", "InstaCorr seed";
        InstaRunNext = "insta run next", "InstaCorr 换下一个 run", "InstaCorr from the next run";
        InstaOff = "insta off", "关掉 InstaCorr", "InstaCorr off";
        InstaClean = "insta clean on|off", "InstaCorr 清理（全脑信号、带通、运动一起开关）", "InstaCorr cleaning (global, band and motion together)";
        InstaCleanOne = "insta clean gs|band|motion on|off", "InstaCorr 的一种清理", "One InstaCorr cleaning";
        InstaRadius = "insta radius MM", "InstaCorr 种子半径", "InstaCorr seed radius";
        Coverage = "coverage on|off", "功能像覆盖", "Functional coverage";
        SegmentMode = "segment-mode on|off", "画分割模式", "Segmentation mode";
        Depth4dRadius = "depth4d radius 6|10|15", "4D 深度剖面的半径（毫米）", "The 4D depth profile's radius (mm)";
        Depth4dExport = "depth4d export FILE", "导出 4D 深度剖面", "Export the 4D depth profile";
        FourdExport = "fourd export FILE", "导出 4D 表", "Export the 4D table";
    }
    Compare "比较" "Compare" {
        Pair = "pair FILE", "两张图并排", "Two images side by side";
        PairOff = "pair off", "取消并排", "End the pair";
        CompareSubjects = "compare subjects [KIND]", "所有被试并排", "Every subject side by side";
        CompareOff = "compare off", "关掉被试并排", "Close the subjects grid";
        CompareSide = "compare side K", "被试并排时左右换边", "Swap sides in the subjects grid";
        ImageUnder = "image-under F", "网格下面垫一张影像", "An image under the grid";
    }
    Notes "记录板" "Notes" {
        Notes = "notes", "列出记录", "List notes";
        NoteAdd = "note add TEXT…", "在十字线处写一条", "Write a note at the crosshair";
        NoteGo = "note go K", "跳回某条记录", "Go to a note";
        NoteResolve = "note resolve K", "标为解决", "Mark resolved";
    }
    Atlas "脑区与图谱" "Regions and atlases" {
        Region = "region [X Y Z]", "脑区名、概率、各图谱来源", "Region name, probability, atlas sources";
        RegionFind = "region find NAME… [--go]", "按名字找脑区", "Find a region by name";
        RegionThreshold = "region threshold P", "概率门槛（0–1，或百分数）", "Probability threshold (0–1, or a percentage)";
        RegionCopyToSeg = "region copy-to-seg", "指针下的脑区复制进分割", "Copy the region into the segmentation";
        Pointer = "pointer on|off", "脑区指针常开", "Region pointer on or off";
        AtlasList = "atlas list", "图谱", "Atlases";
        AtlasGet ! "atlas get NAME", "下载标准图谱", "Download a standard atlas";
        AtlasTakeOut = "atlas take-out N", "从图谱组里拿出", "Take out of the atlas group";
        AtlasPutBack = "atlas put-back N", "放回图谱组", "Put back into the atlas group";
        AtlasMoveBefore = "atlas move N before M", "图谱组排序", "Reorder the atlas group";
        AtlasAsSeg = "atlas as-seg N", "把图谱当分割打开", "Open an atlas as segmentation";
        AtlasPathsAdd ! "atlas paths add DIR", "设置里加图谱路径", "Add an atlas path in Settings";
        AtlasNames = "atlas names N FILE", "给第 N 个图谱一张名字表", "A name table for atlas N";
    }
    Share "分享与协作" "Sharing" {
        Collab ! "collab on|off", "协作开关", "Collaboration on or off";
        ShareStart ! "share start file|subject|workspace|folder", "本机分享", "Share from this machine";
        ShareStop = "share stop", "停止分享", "Stop sharing";
        ShareLeave = "share leave", "离开分享", "Leave the share";
        ShareSaveCopy = "share save-copy", "存一份对方的", "Save a copy of theirs";
        Members = "members", "成员与角色", "Members and roles";
        Role ! "role NAME follow|view|comment|edit", "改角色", "Change a role";
        Kick ! "kick NAME", "请人走", "Ask someone to leave";
        Nearby = "nearby", "附近的人", "People nearby";
        NearbyOn = "nearby on|off", "听不听局域网里的分享", "Listen for shares on the local network";
        Knock ! "knock NAME", "敲门", "Knock";
        Join ! "join URL", "连服务器", "Join a server";
        FollowBack = "follow back", "回到分享者（F）", "Back to the sharer (F)";
        Follow = "follow NAME", "跟随某人", "Follow someone";
        FollowOff = "follow off", "不跟随", "Stop following";
        Conflicts = "conflicts", "冲突", "Conflicts";
        Conflict = "conflict next|mine|theirs", "下一处冲突；用我的或对方的", "Next conflict; keep mine or theirs";
        Devices = "devices", "认得的设备与服务器", "Known devices and servers";
        DevicesCode = "devices code", "我的码", "My code";
        DeviceForget = "device forget NAME", "忘掉设备", "Forget a device";
        ServerForget = "server forget NAME", "忘掉服务器", "Forget a server";
        ServerKey ! "server key accept|refuse", "服务器钥匙变了：认或不认", "Server key changed: accept or refuse";
    }
    Settings "设置" "Settings" {
        Lang = "lang zh|en", "界面语言", "Interface language";
        Motion = "motion off|light|full", "动效", "Motion";
        RingList = "ring list", "快捷环", "Quick ring";
        RingSet = "ring set SLOT CODE", "快捷环的一格", "A quick ring slot";
        Pin = "pin add|remove CODE", "钉住的选项", "Pinned options";
        Column = "column rail|full", "右栏收起或展开", "Right column folded or full";
        Home = "home", "回到起始页", "Back to the start page";
    }
    Compute "计算" "Compute" {
        Compute = "compute on|off", "启用计算单元", "Compute unit on or off";
        ComputeOpen = "compute open|close", "计算窗口", "Compute window";
        ComputeInstall ! "compute install", "装计算环境（约 2 GB）", "Install the environment (about 2 GB)";
        ComputeUpdate ! "compute update", "更新计算环境", "Update the environment";
        ComputeRemoveEnv ! "compute remove-env", "删掉计算环境", "Remove the environment";
        ComputeRollback ! "compute rollback", "退回上一版计算环境", "Roll the environment back";
        DataCheck = "data check", "DATA：BIDS 缺的字段", "DATA: missing BIDS fields";
        DataFix = "data fix FIELD VALUE… [--all]", "补 BIDS 字段（--all 给所有缺它的被试，不然只给第一个）", "Fill a BIDS field (--all: every subject lacking it, else the first)";
        ProcSubjects = "proc subjects SUB…", "PROC 选被试", "PROC subjects";
        ProcSet = "proc set KEY VALUE", "PROC 设一项", "Set a PROC option";
        ProcImport = "proc import CMD…", "粘贴一条 ffs_autoproc 命令", "Paste an ffs_autoproc command";
        ProcRun ! "proc run", "跑 PROC", "Run PROC";
        ProcStop = "proc stop", "停 PROC", "Stop PROC";
        ProcSave = "proc save", "存配方", "Save the recipe";
        ProcRecipe = "proc recipe NAME", "换配方", "Switch recipe";
        ProcVersion = "proc version file|latest", "用文件里的版本或最新", "Version from the file or latest";
        ProcQc = "proc qc [SUB]", "ffs 的 QC：标了 WARN 的和每阶段一个数（给 SUB 列全部指标和图）", "ffs's QC: its WARNs and one number per stage (SUB: every metric and figure)";
        ProcQcShow = "proc qc show SUB N", "把 SUB 的第 N 张 QC 图铺在视图上", "Fill the views with SUB's QC figure N";
        ProcQcClose = "proc qc close", "收起 QC 图", "Put the QC figure away";
        ToolsList = "tools list [VERB]", "TOOLS：ffs 命令", "TOOLS: ffs commands";
        ToolsRun ! "tools run CMD…", "跑一个 ffs 命令", "Run an ffs command";
        ToolsSet = "tools set CMD FLAG VALUE…", "TOOLS 里某个命令的选项", "An option of a TOOLS command";
        ToolsStop = "tools stop", "停 TOOLS", "Stop TOOLS";
        ToolsRefresh = "tools refresh", "刷新 TOOLS", "Refresh TOOLS";
        Runs = "runs", "运行记录", "Runs";
        RunsCompare = "runs compare A B [--step K]", "两次运行逐阶段比较", "Compare two runs step by step";
        RunsExport = "runs export FILE", "导出比较", "Export the comparison";
    }
}

impl Verb {
    /// The command's first words, e.g. `layer set` (for listings).
    pub fn words(self) -> String {
        let mut out = Vec::new();
        for t in self.spec().pattern.split_whitespace() {
            if is_literal(t) {
                out.push(t);
            } else {
                break;
            }
        }
        out.join(" ")
    }

    pub fn help(self, zh: bool) -> &'static str {
        let s = self.spec();
        if zh { s.zh } else { s.en }
    }
}

// ---- patterns ----------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
enum Tok {
    Lit(&'static str),
    Choice(Vec<&'static str>),
    Val,
    Rest,
    Opt(Vec<Tok>),
}

#[derive(Debug, Clone)]
struct FlagSpec {
    name: &'static str,
    /// `None`: a switch. `Some(choices)`: takes a value (empty: any).
    value: Option<Vec<&'static str>>,
    required: bool,
    repeat: bool,
}

#[derive(Debug, Clone, Default)]
struct Pattern {
    toks: Vec<Tok>,
    flags: Vec<FlagSpec>,
}

fn is_literal(t: &str) -> bool {
    let mut c = t.chars();
    c.next().is_some_and(|f| f.is_ascii_lowercase() || f.is_ascii_digit())
        && t.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

fn tok(t: &'static str) -> Tok {
    if t.ends_with('…') {
        return Tok::Rest;
    }
    if t.contains('|') {
        let alts: Vec<&'static str> = t.split('|').collect();
        // `F|none`: a value that may also be the word.
        if alts.iter().any(|a| a.starts_with(|c: char| c.is_ascii_uppercase())) {
            return Tok::Val;
        }
        return Tok::Choice(alts);
    }
    if is_literal(t) { Tok::Lit(t) } else { Tok::Val }
}

fn flag_value(t: &'static str) -> Vec<&'static str> {
    if t.contains('|') { t.split('|').collect() } else { Vec::new() }
}

fn pattern(p: &'static str) -> Pattern {
    let words: Vec<&'static str> = p.split_whitespace().collect();
    let mut out = Pattern::default();
    let mut i = 0;
    while i < words.len() {
        let w = words[i];
        if let Some(inner) = w.strip_prefix('[') {
            // An optional group, up to the word that closes it.
            let mut group = vec![inner];
            let mut repeat = false;
            loop {
                let last = group.last_mut().unwrap();
                if let Some(s) = last.strip_suffix("]…") {
                    *last = s;
                    repeat = true;
                    break;
                }
                if let Some(s) = last.strip_suffix(']') {
                    *last = s;
                    break;
                }
                i += 1;
                group.push(words[i]);
            }
            if group[0].starts_with("--") {
                out.flags.push(FlagSpec {
                    name: group[0],
                    value: group.get(1).map(|v| flag_value(v)),
                    required: false,
                    repeat,
                });
            } else {
                out.toks.push(Tok::Opt(group.into_iter().map(tok).collect()));
            }
        } else if w.starts_with("--") {
            let value = words.get(i + 1).filter(|v| !v.starts_with("--") && !is_literal(v));
            out.flags.push(FlagSpec {
                name: w,
                value: value.map(|v| flag_value(v)),
                required: true,
                repeat: false,
            });
            if value.is_some() {
                i += 1;
            }
        } else {
            out.toks.push(tok(w));
        }
        i += 1;
    }
    out
}

// ---- actions -----------------------------------------------------------

/// One operation with its words: what a button or a `ctl` line asks for.
#[derive(Debug, Clone, PartialEq)]
pub struct Action {
    pub verb: Verb,
    /// Each choice and value of the pattern, in order (`None`: an
    /// optional part left out).
    slots: Vec<Option<String>>,
    rest: Vec<String>,
    flags: Vec<(&'static str, Option<String>)>,
    /// Where relative paths start: the caller's directory.
    base: Option<std::path::PathBuf>,
}

/// Why a line is not an action, or why the app could not do it. Exit
/// codes follow board Ctl 03 A.
#[derive(Debug, Clone, PartialEq)]
pub enum CtlError {
    /// No command starts with these words.
    Unknown(String),
    /// The command is right, its words are not: shows its usage.
    Usage(Verb, String),
    /// More than one command reads these words the same way.
    Ambiguous(Vec<Verb>),
    /// In the table, not yet carried out by the app.
    NotYet(Verb),
    /// The app tried and could not; the reason in both languages.
    Failed { zh: String, en: String },
    /// No VoxelBase is running with the switch on.
    NotOpen,
}

impl CtlError {
    pub fn failed(zh: impl Into<String>, en: impl Into<String>) -> Self {
        CtlError::Failed { zh: zh.into(), en: en.into() }
    }

    pub fn exit_code(&self) -> u8 {
        match self {
            CtlError::Unknown(_) | CtlError::Usage(..) | CtlError::Ambiguous(_) => 1,
            CtlError::NotYet(_) | CtlError::Failed { .. } => 2,
            CtlError::NotOpen => 3,
        }
    }

    pub fn text(&self, zh: bool) -> String {
        match self {
            CtlError::Unknown(w) if zh => format!("没有这条命令：{w}（voxelbase ctl help 列出全部）"),
            CtlError::Unknown(w) => format!("no such command: {w} (voxelbase ctl help lists them all)"),
            CtlError::Usage(v, why) if zh => format!("{why}\n用法：voxelbase ctl {}", v.spec().pattern),
            CtlError::Usage(v, why) => format!("{why}\nusage: voxelbase ctl {}", v.spec().pattern),
            CtlError::Ambiguous(vs) => {
                let list: Vec<&str> = vs.iter().map(|v| v.spec().pattern).collect();
                if zh {
                    format!("这几条都读得通，请写全：{}", list.join(" ｜ "))
                } else {
                    format!("several commands read this way; spell it out: {}", list.join(" | "))
                }
            }
            CtlError::NotYet(v) if zh => format!("“{}”还没接上（在表里，App 还不会做）", v.words()),
            CtlError::NotYet(v) => format!("“{}” is not wired up yet (in the table, not yet done by the app)", v.words()),
            CtlError::Failed { zh: t, .. } if zh => t.clone(),
            CtlError::Failed { en: t, .. } => t.clone(),
            CtlError::NotOpen if zh => "VoxelBase 没开，或没打开命令行控制：打开 App，在工作区菜单里选“允许命令行控制”，或用 voxelbase --ctl 启动".into(),
            CtlError::NotOpen => "VoxelBase is not running, or command-line control is off: open the app and pick “Allow command-line control” in the workspace menu, or start it with voxelbase --ctl".into(),
        }
    }
}

impl fmt::Display for CtlError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.text(false))
    }
}

impl std::error::Error for CtlError {}

/// What an action answers: text for people, JSON for programs (03 A).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Reply {
    pub text: String,
    pub json: Option<serde_json::Value>,
}

impl Reply {
    pub fn none() -> Self {
        Reply::default()
    }
    pub fn text(text: impl Into<String>) -> Self {
        Reply { text: text.into(), json: None }
    }
}

struct Matched {
    slots: Vec<Option<String>>,
    rest: Vec<String>,
    /// Literal words and choices matched: the more, the better the fit.
    score: usize,
}

fn match_toks(toks: &[Tok], words: &[String], acc: &mut Matched) -> bool {
    let Some((t, more)) = toks.split_first() else {
        return words.is_empty();
    };
    match t {
        Tok::Lit(l) => {
            if words.first().is_some_and(|w| w == l) {
                acc.score += 1;
                if match_toks(more, &words[1..], acc) {
                    return true;
                }
                acc.score -= 1;
            }
            false
        }
        Tok::Choice(alts) => {
            if let Some(w) = words.first().filter(|w| alts.contains(&w.as_str())) {
                acc.score += 1;
                acc.slots.push(Some(w.clone()));
                if match_toks(more, &words[1..], acc) {
                    return true;
                }
                acc.slots.pop();
                acc.score -= 1;
            }
            false
        }
        Tok::Val => {
            if let Some(w) = words.first() {
                acc.slots.push(Some(w.clone()));
                if match_toks(more, &words[1..], acc) {
                    return true;
                }
                acc.slots.pop();
            }
            false
        }
        Tok::Rest => {
            // One or more words, leaving what the rest of the pattern
            // needs (the rest is greedy).
            for take in (1..=words.len()).rev() {
                let before = acc.rest.len();
                acc.rest.extend(words[..take].iter().cloned());
                if match_toks(more, &words[take..], acc) {
                    return true;
                }
                acc.rest.truncate(before);
            }
            false
        }
        Tok::Opt(inner) => {
            let slots = acc.slots.len();
            let score = acc.score;
            let mut with: Vec<Tok> = inner.clone();
            with.extend(more.iter().cloned());
            if match_toks(&with, words, acc) {
                return true;
            }
            acc.slots.truncate(slots);
            acc.score = score;
            acc.slots.extend(std::iter::repeat_n(None, count_slots(inner)));
            if match_toks(more, words, acc) {
                return true;
            }
            acc.slots.truncate(slots);
            false
        }
    }
}

fn count_slots(toks: &[Tok]) -> usize {
    toks.iter()
        .map(|t| match t {
            Tok::Choice(_) | Tok::Val => 1,
            Tok::Opt(inner) => count_slots(inner),
            Tok::Lit(_) | Tok::Rest => 0,
        })
        .sum()
}

/// A flag word: `--name`, not a negative number.
fn is_flag(w: &str) -> bool {
    w.len() > 2 && w.starts_with("--") && !w[2..].starts_with(|c: char| c.is_ascii_digit() || c == '.')
        || w == "--3d"
}

fn try_verb(verb: Verb, words: &[String]) -> Result<(Action, usize), (usize, String)> {
    let p = pattern(verb.spec().pattern);
    let mut pos = Vec::new();
    let mut flags: Vec<(&'static str, Option<String>)> = Vec::new();
    let mut i = 0;
    let mut bad: Option<String> = None;
    while i < words.len() {
        let w = &words[i];
        if is_flag(w) {
            let Some(f) = p.flags.iter().find(|f| f.name == w) else {
                bad.get_or_insert(format!("unknown option {w}"));
                i += 1;
                continue;
            };
            if !f.repeat && flags.iter().any(|(n, _)| *n == f.name) {
                bad.get_or_insert(format!("{w} given twice"));
            }
            let value = match &f.value {
                None => None,
                Some(choices) => {
                    let Some(v) = words.get(i + 1) else {
                        bad.get_or_insert(format!("{w} needs a value"));
                        break;
                    };
                    if !choices.is_empty() && !choices.contains(&v.as_str()) {
                        bad.get_or_insert(format!("{w} takes {}", choices.join("|")));
                    }
                    i += 1;
                    Some(v.clone())
                }
            };
            flags.push((f.name, value));
        } else {
            pos.push(w.clone());
        }
        i += 1;
    }
    for f in p.flags.iter().filter(|f| f.required) {
        if !flags.iter().any(|(n, _)| *n == f.name) {
            bad.get_or_insert(format!("{} is needed", f.name));
        }
    }
    // How far the literal words got: picks which usage to show.
    let lits = p
        .toks
        .iter()
        .zip(pos.iter())
        .take_while(|(t, w)| matches!(t, Tok::Lit(l) if l == w))
        .count();
    if let Some(why) = bad {
        return Err((lits, why));
    }
    let mut m = Matched { slots: Vec::new(), rest: Vec::new(), score: 0 };
    if !match_toks(&p.toks, &pos, &mut m) {
        return Err((lits, "these words do not fit".into()));
    }
    let score = m.score;
    Ok((Action { verb, slots: m.slots, rest: m.rest, flags, base: None }, score))
}

impl Action {
    /// A verb with no words of its own (`undo`, `save`, `3d flip`).
    pub fn bare(verb: Verb) -> Action {
        Action { verb, slots: Vec::new(), rest: Vec::new(), flags: Vec::new(), base: None }
    }

    /// A ⌘K command (`do CODE`): the palette and the ring go through this.
    pub fn cmd(cmd: crate::commands::Cmd) -> Action {
        Action { verb: Verb::Do, slots: vec![Some(cmd.code())], rest: Vec::new(), flags: Vec::new(), base: None }
    }

    /// One `ctl` line, already split into words.
    pub fn parse<S: AsRef<str>>(words: &[S]) -> Result<Action, CtlError> {
        let words: Vec<String> = words.iter().map(|w| w.as_ref().to_string()).collect();
        let Some(first) = words.first() else {
            return Err(CtlError::Unknown(String::new()));
        };
        let mut best: Vec<(usize, Action)> = Vec::new();
        let mut near: Option<(usize, Verb, String)> = None;
        for &v in Verb::ALL {
            match try_verb(v, &words) {
                Ok((a, score)) => best.push((score, a)),
                Err((lits, why)) if lits > 0 => {
                    if near.as_ref().is_none_or(|(n, _, _)| lits > *n) {
                        near = Some((lits, v, why));
                    }
                }
                Err(_) => {}
            }
        }
        let top = best.iter().map(|(s, _)| *s).max();
        let mut best: Vec<Action> = best.into_iter().filter(|(s, _)| Some(*s) == top).map(|(_, a)| a).collect();
        match best.len() {
            1 => Ok(best.pop().unwrap()),
            0 => match near {
                Some((_, v, why)) => Err(CtlError::Usage(v, why)),
                None => Err(CtlError::Unknown(first.clone())),
            },
            _ => Err(CtlError::Ambiguous(best.into_iter().map(|a| a.verb).collect())),
        }
    }

    /// One line as typed (in a `run` file, or built by a button).
    pub fn line(line: &str) -> Result<Action, CtlError> {
        let words = split_line(line).map_err(|e| CtlError::Unknown(e.to_string()))?;
        Action::parse(&words)
    }

    /// Relative paths start at `dir` (the caller's working directory).
    pub fn with_base(mut self, dir: Option<std::path::PathBuf>) -> Action {
        self.base = dir;
        self
    }

    /// A path as written, made absolute against the caller's directory.
    pub fn resolve(&self, p: &str) -> std::path::PathBuf {
        let p = std::path::Path::new(p);
        match &self.base {
            Some(b) if p.is_relative() => b.join(p),
            _ => p.to_path_buf(),
        }
    }

    /// The `i`th value as a path.
    pub fn path(&self, i: usize) -> Result<std::path::PathBuf, CtlError> {
        Ok(self.resolve(self.arg(i)?))
    }

    /// The `i`th choice or value of the pattern.
    pub fn arg(&self, i: usize) -> Result<&str, CtlError> {
        self.opt(i).ok_or_else(|| CtlError::Usage(self.verb, format!("value {} is missing", i + 1)))
    }

    /// The `i`th choice or value, if given (optional parts).
    pub fn opt(&self, i: usize) -> Option<&str> {
        self.slots.get(i).and_then(|s| s.as_deref())
    }

    /// The `i`th value as a number.
    pub fn num<T: std::str::FromStr>(&self, i: usize) -> Result<T, CtlError> {
        let w = self.arg(i)?;
        w.parse().map_err(|_| CtlError::Usage(self.verb, format!("not a number: {w}")))
    }

    /// The `i`th value as a number, if given.
    pub fn num_opt<T: std::str::FromStr>(&self, i: usize) -> Result<Option<T>, CtlError> {
        match self.opt(i) {
            None => Ok(None),
            Some(_) => self.num(i).map(Some),
        }
    }

    /// The words of a `NAME…` part.
    pub fn rest(&self) -> &[String] {
        &self.rest
    }

    /// The words of a `POINT…` part as numbers.
    pub fn rest_nums(&self) -> Result<Vec<f32>, CtlError> {
        self.rest
            .iter()
            .map(|w| w.parse().map_err(|_| CtlError::Usage(self.verb, format!("not a number: {w}"))))
            .collect()
    }

    /// Whether a switch is on (`--voxel`).
    pub fn flag(&self, name: &str) -> bool {
        self.flags.iter().any(|(n, _)| *n == name)
    }

    /// A flag's value (`--pane ax`).
    pub fn value(&self, name: &str) -> Option<&str> {
        self.flags.iter().find(|(n, _)| *n == name).and_then(|(_, v)| v.as_deref())
    }

    /// A repeated flag's values (`--overlay a --overlay b`).
    pub fn values(&self, name: &str) -> Vec<&str> {
        self.flags.iter().filter(|(n, _)| *n == name).filter_map(|(_, v)| v.as_deref()).collect()
    }
}

/// Split a line into words: spaces separate, double quotes keep a phrase
/// together (`layer set 1 threshold "p .001"`), `#` starts a comment.
pub fn split_line(line: &str) -> Result<Vec<String>, &'static str> {
    let mut words = Vec::new();
    let mut cur = String::new();
    let mut quoted = false;
    let mut any = false;
    for c in line.chars() {
        match c {
            '"' => {
                quoted = !quoted;
                any = true;
            }
            '#' if !quoted => break,
            c if c.is_whitespace() && !quoted => {
                if any {
                    words.push(std::mem::take(&mut cur));
                    any = false;
                }
            }
            c => {
                cur.push(c);
                any = true;
            }
        }
    }
    if quoted {
        return Err("unclosed quote");
    }
    if any {
        words.push(cur);
    }
    Ok(words)
}

// ---- docs/CTL.md ---------------------------------------------------------

/// The command reference, generated from the table (board Ctl 02′ G2).
pub fn markdown() -> String {
    let mut s = String::new();
    s.push_str("# voxelbase ctl\n\n");
    s.push_str("<!-- Generated from crates/vb-app/src/ctl.rs by\n");
    s.push_str("     `cargo run -p vb-app --example ctl_doc`; a test compares it. Do not edit. -->\n\n");
    let n = Verb::ALL.len();
    let c = Verb::ALL.iter().filter(|v| v.spec().consent).count();
    s.push_str(&format!(
        "从命令行控制正在用的 VoxelBase（画板 Ctl）。共 {n} 条命令；● {c} 条要人在 App 里点头。\n\n"
    ));
    s.push_str(&format!(
        "Control the running VoxelBase from the command line (board Ctl). {n} commands; ● {c} need a person to agree in the app.\n"
    ));
    for &g in Group::ALL {
        s.push_str(&format!("\n## {} · {}\n\n", g.zh(), g.en()));
        s.push_str("| 命令 · Command | 说明 | Help | ● |\n|---|---|---|---|\n");
        for v in Verb::ALL.iter().filter(|v| v.spec().group == g) {
            let sp = v.spec();
            let cell = |t: &str| t.replace('|', "\\|");
            s.push_str(&format!(
                "| `{}` | {} | {} | {} |\n",
                cell(sp.pattern),
                cell(sp.zh),
                cell(sp.en),
                if sp.consent { "●" } else { "" }
            ));
        }
    }
    s
}

// ---- G3: buttons that bypass the table -----------------------------------

/// Event handlers in a shell source file that change something without
/// going through `perform` (board Ctl 02′ G3). A handler that only moves the
/// interface (opens a menu, focuses a field) says so with a
/// `// ctl: ui-only` comment inside it.
pub fn bypasses(src: &str) -> usize {
    const HANDLERS: [&str; 5] = [".on_click(", ".on_mouse_down(", ".on_mouse_up(", ".on_drop(", ".on_drag("];
    let mut n = 0;
    for h in HANDLERS {
        let mut from = 0;
        while let Some(at) = src[from..].find(h) {
            let start = from + at + h.len();
            // The handler's own parentheses.
            let mut depth = 1;
            let mut end = start;
            for (i, c) in src[start..].char_indices() {
                match c {
                    '(' => depth += 1,
                    ')' => {
                        depth -= 1;
                        if depth == 0 {
                            end = start + i;
                            break;
                        }
                    }
                    _ => {}
                }
            }
            let body = &src[start..end.max(start)];
            if !body.contains("perform(") && !body.contains("perform_ui(") && !body.contains("perform_cmd(") && !body.contains("ctl: ui-only") {
                n += 1;
            }
            from = end.max(start);
        }
    }
    n
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A line the pattern reads, optional parts left out or put in.
    fn example(p: &'static str, full: bool) -> Vec<String> {
        fn toks(ts: &[Tok], full: bool, out: &mut Vec<String>) {
            for t in ts {
                match t {
                    Tok::Lit(l) => out.push(l.to_string()),
                    Tok::Choice(a) => out.push(a[0].to_string()),
                    Tok::Val | Tok::Rest => out.push("1".into()),
                    Tok::Opt(inner) if full => toks(inner, full, out),
                    Tok::Opt(_) => {}
                }
            }
        }
        let pat = pattern(p);
        let mut out = Vec::new();
        toks(&pat.toks, full, &mut out);
        for f in pat.flags.iter().filter(|f| f.required || full) {
            out.push(f.name.to_string());
            if let Some(v) = &f.value {
                out.push(v.first().copied().unwrap_or("1").to_string());
            }
        }
        out
    }

    #[test]
    fn every_pattern_reads_its_own_example() {
        for &v in Verb::ALL {
            for full in [false, true] {
                let words = example(v.spec().pattern, full);
                let got = Action::parse(&words);
                assert_eq!(got.as_ref().map(|a| a.verb), Ok(v), "{:?}: {words:?} → {got:?}", v);
            }
        }
    }

    #[test]
    fn patterns_are_unique() {
        let mut seen = std::collections::HashSet::new();
        for v in Verb::ALL {
            assert!(seen.insert(v.spec().pattern), "{v:?}");
        }
    }

    #[test]
    fn reads_values_and_flags() {
        let a = Action::line("crosshair 12 -40 8.5 --voxel").unwrap();
        assert_eq!(a.verb, Verb::Crosshair);
        assert_eq!(a.num::<f32>(1).unwrap(), -40.0);
        assert!(a.flag("--voxel"));
        let a = Action::line("layer set 2 threshold \"p .001\"").unwrap();
        assert_eq!(a.verb, Verb::LayerSetThreshold);
        assert_eq!(a.arg(1).unwrap(), "p .001");
        let a = Action::line("slice -3 --pane ax").unwrap();
        assert_eq!((a.verb, a.arg(0).unwrap(), a.value("--pane")), (Verb::Slice, "-3", Some("ax")));
        let a = Action::line("slice go 40").unwrap();
        assert_eq!(a.verb, Verb::SliceGo);
        let a = Action::line("frame next").unwrap();
        assert_eq!(a.verb, Verb::FrameStep);
        let a = Action::line("open a.nii --overlay z1.nii --overlay z2.nii").unwrap();
        assert_eq!(a.values("--overlay"), ["z1.nii", "z2.nii"]);
        let a = Action::line("value").unwrap();
        assert_eq!((a.verb, a.opt(0)), (Verb::Value, None));
        let a = Action::line("stroke 1 2 3 4 5 6 --pane ax").unwrap();
        assert_eq!(a.rest_nums().unwrap(), [1.0, 2.0, 3.0, 4.0, 5.0, 6.0]);
        let a = Action::line("3d on").unwrap();
        assert_eq!(a.verb, Verb::D3OnOff);
    }

    #[test]
    fn wrong_words_say_how() {
        assert!(matches!(Action::line("frobnicate"), Err(CtlError::Unknown(_))));
        assert!(matches!(Action::line("layout sideways"), Err(CtlError::Usage(Verb::Layout, _))));
        assert!(matches!(Action::line("crosshair 1 2"), Err(CtlError::Usage(Verb::Crosshair, _))));
        assert_eq!(Action::line("layout").unwrap_err().exit_code(), 1);
    }

    #[test]
    fn splits_lines() {
        assert_eq!(split_line(r#"note add "two words" # why"#).unwrap(), ["note", "add", "two words"]);
        assert_eq!(split_line(r#"x """#).unwrap(), ["x", ""]);
        assert!(split_line("\"open").is_err());
    }

    #[test]
    fn doc_is_current() {
        let doc = include_str!("../../../docs/CTL.md");
        assert!(
            doc == markdown(),
            "docs/CTL.md is out of date: cargo run -p vb-app --example ctl_doc"
        );
    }

    #[test]
    fn bypass_counter() {
        let src = r#"
            .on_click(cx.listener(|this, _, _, cx| this.save(cx)))
            .on_click(cx.listener(|this, _, _, cx| this.perform_ui(Action::bare(Verb::Save), cx)))
            .on_click(cx.listener(|this, _, _, cx| {
                // ctl: ui-only
                this.menu = true;
            }))
        "#;
        assert_eq!(bypasses(src), 1);
    }
}

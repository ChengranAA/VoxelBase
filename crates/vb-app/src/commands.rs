//! Every action the user can take, for the ⌘K command palette: the quick
//! ring's actions plus shell actions (files, save, views). Each has a group,
//! a name, English search words and its shortcut, so the palette also
//! teaches the keys.

use crate::quick::QuickAction;

/// Actions the shell carries out (files, dialogs, view state it owns).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShellCmd {
    Save,
    /// Every file with unsaved edits (board SaveKeep 04 A).
    SaveAll,
    /// SAVE under another name, typed in place (SaveKeep 03′).
    SaveAs,
    OpenFile,
    OpenFolder,
    /// Another folder beside the open ones (board Folders 01 A).
    AddFolder,
    /// Take the folder of the open image off the sidebar (Folders 05).
    UnloadFolder,
    /// The open file as NIfTI (`.nii.gz`), where edits are saved.
    ExportNifti,
    /// View arrangements (also the header's layout bar; no keys).
    LayoutQuad,
    LayoutMain,
    LayoutSingle,
    LayoutMontage,
    LayoutPair,
    /// The neighbour strip under the views.
    ToggleStrip,
    /// Montage slices further apart / closer.
    MontageWider,
    MontageCloser,
    /// The next / previous subject with the same layers (recipe).
    NextSubject,
    PrevSubject,
    /// The next subject at its default underlay, without the layers.
    NextSubjectUnderlay,
    PrevImage,
    NextImage,
    ToggleFiles,
    ToggleIntensity,
    CycleColoring,
    ToggleDetail,
    CycleSurfaceLabels,
    ResetSurface,
    MergeBlob,
    ReplaceAll,
    ImportTable,
    ExportTable,
    CycleColormap,
    ToggleLayerMethod,
    ZoomIn,
    ZoomOut,
    /// Renderer, version and memory: what the status bar used to say.
    About,
    /// Mouse gestures (the status bar's hints).
    Gestures,
    /// Lines between voxels when zoomed far in.
    ToggleVoxelGrid,
    /// Draw the segmentation filled, outlined or not at all (board
    /// "Implicit").
    SegShow(crate::laid::SegShow),
    /// Lay the runs' coverage on the anatomy, or take it off.
    Coverage,
    /// Lay the subject's statistic map on as a layer, or take it off.
    Statistic,
    /// Lay InstaCorr on (seeded at the crosshair) or take it off (board
    /// InstaCorr).
    InstaCorr,
    /// InstaCorr from the session's next run.
    InstaCorrRun,
    /// What 3D draws (board Volume3D).
    Draw3d(crate::volume3d::Draw),
    /// How the crosshair cuts 3D.
    Cut3d(crate::volume3d::Cut),
    /// The 3D surface's level back to automatic.
    Level3dAuto,
    /// Look at the 3D view from a side (board Solo3D 01 A).
    LookFrom(crate::solo3d::Side),
    /// The 3D light back to the key light, held by the camera.
    Light3dReset,
    /// The open file from every subject, side by side (board Volume3D 03).
    Subjects,
    /// Close that grid and unload it.
    SubjectsClose,
    /// An image under the meshes, or another one in its place (board
    /// MeshAlone 04 T3).
    ImageUnder,
    /// The region pointer latched on or off (board Pointer 06″ A).
    Pointer,
    /// The atlas region at the crosshair copied into the user's
    /// segmentation as a new label (board Pointer 05′).
    CopyRegion,
    /// The parcellation region under the crosshair on a surface made a
    /// surface ROI (board I3DConflicts 7).
    RoiFromRegion,
    /// The surface cluster above threshold under the crosshair made a
    /// surface ROI (board I3DConflicts 7).
    RoiFromCluster,
    /// One more 3D LEVEL (board I3DStructures 01 A).
    Level3dAdd,
    /// 3D: tissue the darker part / the brighter (board WhiteBg).
    Flip3d,
    /// What 3D shows, written as meshes (board I3DOutIn 07 A).
    ExportMesh(crate::mesh_export::MeshFormat),
    /// The image's volume as OpenVDB, for Blender (board I3DOutIn 07 B).
    ExportVdb,
    /// The FreeSurfer shapes side by side, or one again (board
    /// I3DConflicts 16; the ⋯ can be crowded out, issue #43).
    ShapesSide3d,
    /// The compute window open or closed (board ComputeOpen).
    ToggleCompute,
    /// Paste an ffs_autoproc command into PROC (board ComputeToml 03).
    ImportCommand,
}

impl ShellCmd {
    /// Commands of the compute unit, hidden while it is off (ComputeMenu).
    pub fn compute(self) -> bool {
        matches!(self, ShellCmd::ToggleCompute | ShellCmd::ImportCommand)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cmd {
    Quick(QuickAction),
    Shell(ShellCmd),
}

#[derive(Debug, Clone, Copy)]
pub struct Command {
    pub cmd: Cmd,
    pub group: &'static str,
    pub english: &'static str,
    pub name: &'static str,
    /// English words for search.
    pub alias: &'static str,
    pub key: &'static str,
}

const fn c(
    cmd: Cmd,
    group: &'static str,
    name: &'static str,
    english: &'static str,
    alias: &'static str,
    key: &'static str,
) -> Command {
    Command {
        cmd,
        group,
        name,
        english,
        alias,
        key,
    }
}

impl Cmd {
    /// Stable code (for pins and the ring config).
    pub fn code(self) -> String {
        match self {
            Cmd::Quick(a) => a.code().to_string(),
            Cmd::Shell(s) => format!("shell:{s:?}").to_lowercase(),
        }
    }

    pub fn parse(code: &str) -> Option<Cmd> {
        if let Some(a) = QuickAction::parse(code) {
            return Some(Cmd::Quick(a));
        }
        all().into_iter().map(|c| c.cmd).find(|c| c.code() == code)
    }

    /// Options that can be pinned to the tool card as on/off chips.
    pub fn pinnable(self) -> bool {
        matches!(
            self,
            Cmd::Quick(
                QuickAction::ToggleKeepOthers
                    | QuickAction::ToggleErase
                    | QuickAction::ToggleThreeD
            ) | Cmd::Shell(ShellCmd::ToggleIntensity)
        )
    }
}

/// The palette's list, in display order for an empty query.
pub fn all() -> Vec<Command> {
    use crate::{BrushKind, Tool};
    use QuickAction as Q;
    use ShellCmd as S;
    let q = Cmd::Quick;
    let s = Cmd::Shell;
    vec![
        c(
            q(Q::Tool(Tool::Navigate)),
            "TOOL",
            "导航（十字线）",
            "Navigate (crosshair)",
            "navigate crosshair pointer",
            "V",
        ),
        c(
            q(Q::Tool(Tool::Paint(BrushKind::Sphere))),
            "TOOL",
            "球形画笔",
            "Sphere brush",
            "brush paint sphere",
            "B",
        ),
        c(
            q(Q::Tool(Tool::Paint(BrushKind::Adaptive))),
            "TOOL",
            "自适应画笔",
            "Adaptive brush",
            "adaptive brush intensity",
            "A",
        ),
        c(
            q(Q::Tool(Tool::Paint(BrushKind::Geodesic))),
            "TOOL",
            "测地线画笔",
            "Geodesic brush",
            "geodesic brush",
            "G",
        ),
        c(
            q(Q::Tool(Tool::Grow)),
            "TOOL",
            "边界外推",
            "Grow boundary",
            "grow boundary dilate",
            "O",
        ),
        c(
            q(Q::Tool(Tool::Shrink)),
            "TOOL",
            "边界内收",
            "Shrink boundary",
            "shrink boundary erode",
            "I",
        ),
        c(
            q(Q::Tool(Tool::Fill)),
            "TOOL",
            "填充",
            "Flood fill",
            "fill flood bucket",
            "F",
        ),
        c(
            q(Q::Tool(Tool::Lasso)),
            "TOOL",
            "套索填充",
            "Lasso fill",
            "lasso polygon",
            "P",
        ),
        c(
            q(Q::ToggleErase),
            "TOOL",
            "擦除模式",
            "Erase mode",
            "erase eraser delete",
            "E",
        ),
        c(
            q(Q::ToggleThreeD),
            "TOOL",
            "2D 当前层 / 3D 球体",
            "2D slice / 3D sphere",
            "scope 2d 3d sphere slice",
            "D",
        ),
        c(
            q(Q::ToggleKeepOthers),
            "TOOL",
            "保护其他标签",
            "Protect other labels",
            "protect keep others overwrite",
            "K",
        ),
        c(
            s(S::ToggleIntensity),
            "TOOL",
            "仅绘制强度范围内",
            "Restrict to intensity range",
            "intensity range window threshold",
            "",
        ),
        c(q(Q::Undo), "EDIT", "撤销", "Undo", "undo", "⌘Z"),
        c(q(Q::Redo), "EDIT", "重做", "Redo", "redo", "⌘⇧Z"),
        c(
            q(Q::Interpolate),
            "LABEL",
            "层间插值当前标签",
            "Interpolate current label",
            "interpolate slices",
            "Z",
        ),
        c(
            s(S::MergeBlob),
            "LABEL",
            "合并此块到当前标签",
            "Merge component into current label",
            "merge blob relabel",
            "",
        ),
        c(
            s(S::ReplaceAll),
            "LABEL",
            "全部替换为当前标签",
            "Replace all with current label",
            "replace all relabel",
            "",
        ),
        c(
            q(Q::NewLabel),
            "LABEL",
            "新标签",
            "New label",
            "new label add",
            "",
        ),
        c(
            s(S::ImportTable),
            "LABEL",
            "导入标签表",
            "Import label table",
            "import label table itk freesurfer lut",
            "",
        ),
        c(
            s(S::ExportTable),
            "LABEL",
            "导出标签表",
            "Export label table",
            "export label table",
            "",
        ),
        c(
            q(Q::ToggleLabels),
            "VIEW",
            "显示 / 隐藏标签",
            "Show / hide labels",
            "labels overlay show hide",
            "",
        ),
        c(
            s(S::CycleColormap),
            "VIEW",
            "切换色图",
            "Change colormap",
            "colormap gray",
            "C",
        ),
        c(s(S::ZoomIn), "VIEW", "放大", "Zoom in", "zoom in", "+"),
        c(s(S::ZoomOut), "VIEW", "缩小", "Zoom out", "zoom out", "−"),
        c(
            s(S::ToggleVoxelGrid),
            "VIEW",
            "体素网格线",
            "Voxel grid lines",
            "voxel grid lines edges",
            "",
        ),
        c(
            s(S::SegShow(crate::laid::SegShow::Fill)),
            "VIEW",
            "分割 › 填色",
            "Segmentation › filled",
            "segmentation labels fill show edit",
            "L",
        ),
        c(
            s(S::SegShow(crate::laid::SegShow::Outline)),
            "VIEW",
            "分割 › 轮廓",
            "Segmentation › outlines",
            "segmentation labels outline align alignment check registration",
            "L",
        ),
        c(
            s(S::SegShow(crate::laid::SegShow::Off)),
            "VIEW",
            "分割 › 隐藏",
            "Segmentation › hidden",
            "segmentation labels hide off image only",
            "L",
        ),
        c(
            s(S::Coverage),
            "LAYERS",
            "叠上 / 拿掉功能像覆盖",
            "Lay on / take off functional coverage",
            "coverage field of view fov slab bold run",
            "",
        ),
        c(
            s(S::Statistic),
            "LAYERS",
            "叠上 / 拿掉统计图",
            "Lay on / take off the statistic map",
            "stats statistic zstat threshold cluster activation",
            "",
        ),
        c(
            s(S::Subjects),
            "VIEW",
            "在所有被试里并排",
            "Side by side in every subject",
            "subjects compare grid group all side by side",
            "",
        ),
        c(
            s(S::ImageUnder),
            "LAYERS",
            "在网格下面垫一张影像…",
            "Put an image under the meshes…",
            "mesh surface underlay image under background anatomy",
            "",
        ),
        c(
            s(S::SubjectsClose),
            "VIEW",
            "关掉并排的被试",
            "Close the subjects side by side",
            "subjects close unload grid",
            "",
        ),
        c(
            s(S::InstaCorr),
            "LAYERS",
            "InstaCorr · 以这里为种子 / 拿掉",
            "InstaCorr · seed here / take off",
            "instacorr correlation seed connectivity resting state functional",
            "",
        ),
        c(
            s(S::ToggleCompute),
            "COMPUTE",
            "计算窗口 打开 / 收起",
            "Compute window open / closed",
            "compute ffs autoproc preprocessing proc run pipeline",
            "⌘⇧C",
        ),
        c(
            s(S::ImportCommand),
            "COMPUTE",
            "导入 ffs_autoproc 命令",
            "Import an ffs_autoproc command",
            "import command line ffs autoproc paste toml",
            "",
        ),
        c(
            s(S::Pointer),
            "VIEW",
            "脑区指针 开 / 关",
            "Region pointer on / off",
            "region atlas pointer brain area where name mni",
            "⌥⌥",
        ),
        c(
            s(S::CopyRegion),
            "EDIT",
            "把这个区复制到我的分割",
            "Copy this region to my segmentation",
            "copy region atlas segmentation label new from",
            "",
        ),
        c(
            s(S::RoiFromRegion),
            "EDIT",
            "把这个区做成 ROI",
            "Make this region an ROI",
            "roi region parcellation annot surface label make from",
            "",
        ),
        c(
            s(S::RoiFromCluster),
            "EDIT",
            "把这个团块做成 ROI",
            "Make this cluster an ROI",
            "roi cluster blob statistic threshold surface label make from",
            "",
        ),
        c(
            s(S::ExportMesh(crate::mesh_export::MeshFormat::Glb)),
            "3D",
            "导出表面 · GLB",
            "Export surfaces · GLB",
            "export mesh surface glb gltf blender 3d model save",
            "",
        ),
        c(
            s(S::ExportMesh(crate::mesh_export::MeshFormat::Obj)),
            "3D",
            "导出表面 · OBJ",
            "Export surfaces · OBJ",
            "export mesh surface obj wavefront 3d model save",
            "",
        ),
        c(
            s(S::ExportMesh(crate::mesh_export::MeshFormat::Stl)),
            "3D",
            "导出表面 · STL",
            "Export surfaces · STL",
            "export mesh surface stl print 3d model save",
            "",
        ),
        c(
            s(S::ExportVdb),
            "3D",
            "导出体积 · VDB",
            "Export volume · VDB",
            "export volume vdb openvdb blender glass density save",
            "",
        ),
        c(
            s(S::ShapesSide3d),
            "3D",
            "3D：各形态并排 / 回到一个",
            "3D: shapes side by side / one again",
            "3d shapes side by side pial white inflated sphere flat compare tiles",
            "",
        ),
        c(
            s(S::Level3dAdd),
            "3D",
            "3D：加一层",
            "3D: add a level",
            "3d level add layer iso surface skin bone threshold",
            "",
        ),
        c(
            s(S::Flip3d),
            "3D",
            "3D：反过来（白底的图）",
            "3D: flip (light background)",
            "3d flip invert white light background dark tissue minip threshold",
            "",
        ),

        c(
            s(S::InstaCorrRun),
            "LAYERS",
            "InstaCorr · 换一个功能像",
            "InstaCorr · next run",
            "instacorr run bold change",
            "",
        ),
        c(
            q(Q::ResetView),
            "VIEW",
            "复位视图",
            "Reset view",
            "reset view fit",
            "0",
        ),
        c(
            q(Q::ResetTilt),
            "VIEW",
            "复位斜切",
            "Reset oblique view",
            "reset oblique tilt",
            "\\",
        ),
        c(
            q(Q::ToggleLayers),
            "LAYERS",
            "皮层分层",
            "Toggle cortical layers",
            "cortical layers depth",
            "Y",
        ),
        c(
            s(S::ToggleLayerMethod),
            "LAYERS",
            "等体积 / 等距",
            "Equivolume / equidistant",
            "equivolume equidistant method",
            "U",
        ),
        c(
            q(Q::ToggleSurface),
            "3D",
            "3D 表面",
            "Toggle 3D surface",
            "surface mesh 3d show",
            "S",
        ),
        c(
            s(S::CycleSurfaceLabels),
            "3D",
            "3D：全部标签 / 单个标签",
            "3D: All labels / single label",
            "surface labels set",
            "X",
        ),
        c(
            s(S::ToggleDetail),
            "3D",
            "3D：精度 · 下一档",
            "3D: Detail · next step",
            "surface detail resolution full half millimetre",
            "W",
        ),
        c(
            s(S::Draw3d(crate::volume3d::Draw::Seg)),
            "3D",
            "3D：画分割",
            "3D: Draw the segmentation",
            "draw seg segmentation surface labels",
            "",
        ),
        c(
            s(S::Draw3d(crate::volume3d::Draw::Surface)),
            "3D",
            "3D：画等值面",
            "3D: Draw an iso-surface",
            "draw surface iso threshold render head brain skin",
            "",
        ),
        c(
            s(S::Draw3d(crate::volume3d::Draw::Mip)),
            "3D",
            "3D：最大强度投影",
            "3D: Maximum intensity projection",
            "draw mip maximum intensity projection vessels tof angiography",
            "",
        ),
        c(
            s(S::Draw3d(crate::volume3d::Draw::Glass)),
            "3D",
            "3D：半透明体渲染",
            "3D: Half-clear volume rendering",
            "draw glass volume rendering translucent",
            "",
        ),
        c(
            s(S::Level3dAuto),
            "3D",
            "3D：层回到自动",
            "3D: Levels back to automatic",
            "level threshold auto surface layers otsu reset",
            "",
        ),
        c(
            s(S::Cut3d(crate::volume3d::Cut::Corner)),
            "3D",
            "3D：沿十字线切掉一角",
            "3D: Cut a corner at the crosshair",
            "cut corner open clip slice octant",
            "",
        ),
        c(
            s(S::Cut3d(crate::volume3d::Cut::Half)),
            "3D",
            "3D：沿十字线切掉前一半",
            "3D: Cut the front half at the crosshair",
            "cut half open clip slice plane",
            "",
        ),
        c(
            s(S::Cut3d(crate::volume3d::Cut::Plane)),
            "3D",
            "3D：用镜头方向切",
            "3D: Cut along the view",
            "cut plane knife camera view angle free oblique",
            "",
        ),
        c(
            s(S::Cut3d(crate::volume3d::Cut::Off)),
            "3D",
            "3D：不切",
            "3D: Uncut",
            "cut off close whole uncut",
            "",
        ),
        c(
            s(S::LookFrom(crate::solo3d::Side::R)),
            "3D",
            "3D：从右看",
            "3D: Look from the right",
            "view side look from right r",
            "",
        ),
        c(
            s(S::LookFrom(crate::solo3d::Side::L)),
            "3D",
            "3D：从左看",
            "3D: Look from the left",
            "view side look from left l",
            "",
        ),
        c(
            s(S::LookFrom(crate::solo3d::Side::A)),
            "3D",
            "3D：从前看",
            "3D: Look from the front",
            "view side look from anterior front a",
            "",
        ),
        c(
            s(S::LookFrom(crate::solo3d::Side::P)),
            "3D",
            "3D：从后看",
            "3D: Look from the back",
            "view side look from posterior back p",
            "",
        ),
        c(
            s(S::LookFrom(crate::solo3d::Side::S)),
            "3D",
            "3D：从上看",
            "3D: Look from above",
            "view side look from superior top s",
            "",
        ),
        c(
            s(S::LookFrom(crate::solo3d::Side::I)),
            "3D",
            "3D：从下看",
            "3D: Look from below",
            "view side look from inferior bottom i",
            "",
        ),
        c(
            s(S::Light3dReset),
            "3D",
            "3D：光照复原",
            "3D: Light back to default",
            "light lighting lamp reset key",
            "",
        ),
        c(
            s(S::ResetSurface),
            "3D",
            "3D：复位视角",
            "3D: Reset camera",
            "surface camera reset",
            "R",
        ),
        c(
            s(S::CycleColoring),
            "3D",
            "着色：标签 / 厚度 / 曲率",
            "Color by label / thickness / curvature",
            "coloring thickness curvature qc",
            "J",
        ),
        c(
            q(Q::TopologyCheck),
            "3D",
            "拓扑检查 / 下一处",
            "Topology check / next issue",
            "topology check genus holes",
            "Q",
        ),
        c(
            q(Q::NextConflict),
            "COLLAB",
            "下一处冲突",
            "Next conflict",
            "conflict next collaboration",
            "N",
        ),
        c(
            q(Q::AddNote),
            "COLLAB",
            "在十字线处记录",
            "Add note at crosshair",
            "note pin comment",
            ";",
        ),
        c(s(S::Save), "FILE", "保存", "Save", "save write", "⌘S"),
        c(
            s(S::SaveAll),
            "FILE",
            "全存",
            "Save all",
            "save all files write",
            "⌥⌘S",
        ),
        c(
            s(S::SaveAs),
            "FILE",
            "换个名字存",
            "Save as…",
            "save as rename name",
            "⇧⌘S",
        ),
        c(
            s(S::OpenFile),
            "FILE",
            "打开图像",
            "Open image",
            "open file nifti",
            "⌘O",
        ),
        c(
            s(S::OpenFolder),
            "FILE",
            "打开文件夹",
            "Open folder",
            "open folder bids dataset",
            "⌘⇧O",
        ),
        c(
            s(S::AddFolder),
            "FILE",
            "加一个文件夹到侧栏…",
            "Add a folder to the sidebar…",
            "add folder another second several sidebar",
            "",
        ),
        c(
            s(S::UnloadFolder),
            "FILE",
            "拿掉当前文件夹",
            "Unload this folder",
            "unload remove close folder sidebar",
            "",
        ),
        c(
            s(S::LayoutQuad),
            "VIEW",
            "2×2 视图",
            "2×2 views",
            "layout quad four views",
            "",
        ),
        c(
            s(S::LayoutMain),
            "VIEW",
            "1+3 视图",
            "1+3 views",
            "layout main big view",
            "",
        ),
        c(
            s(S::LayoutSingle),
            "VIEW",
            "单视图",
            "Single view",
            "layout single one view",
            "",
        ),
        c(
            s(S::LayoutMontage),
            "VIEW",
            "蒙太奇",
            "Montage",
            "layout montage slices grid afni",
            "",
        ),
        c(
            s(S::LayoutPair),
            "VIEW",
            "两个影像并排",
            "Pair images",
            "layout pair side by side compare",
            "",
        ),
        c(
            s(S::ToggleStrip),
            "VIEW",
            "邻层条",
            "Neighbour strip",
            "neighbour strip adjacent slices",
            "K",
        ),
        c(
            s(S::MontageWider),
            "VIEW",
            "蒙太奇层距加大",
            "Montage: slices further apart",
            "montage step wider",
            "",
        ),
        c(
            s(S::MontageCloser),
            "VIEW",
            "蒙太奇层距减小",
            "Montage: slices closer",
            "montage step closer",
            "",
        ),
        c(
            s(S::NextSubject),
            "FILE",
            "下一个被试",
            "Next subject",
            "next subject recipe layers",
            "⌘⇧↓",
        ),
        c(
            s(S::PrevSubject),
            "FILE",
            "上一个被试",
            "Previous subject",
            "previous subject recipe layers",
            "⌘⇧↑",
        ),
        c(
            s(S::NextSubjectUnderlay),
            "FILE",
            "下一个被试（只换底图）",
            "Next subject (underlay only)",
            "next subject underlay only",
            "",
        ),
        c(
            s(S::ExportNifti),
            "FILE",
            "导出为 NIfTI",
            "Export as NIfTI",
            "export nifti convert dicom nii gz",
            "",
        ),
        c(
            s(S::NextImage),
            "FILE",
            "下一个图像",
            "Next image",
            "next image file",
            "⌘↓",
        ),
        c(
            s(S::PrevImage),
            "FILE",
            "上一个图像",
            "Previous image",
            "previous image file",
            "⌘↑",
        ),
        c(
            s(S::ToggleFiles),
            "FILE",
            "文件导航",
            "File navigator",
            "files navigator drawer browse",
            "`",
        ),
        c(
            s(S::Gestures),
            "HELP",
            "鼠标操作提示",
            "Mouse controls",
            "help mouse gestures hints crosshair oblique",
            "",
        ),
        c(
            s(S::About),
            "HELP",
            "渲染器与版本",
            "Renderer and version",
            "about gpu renderer version info cache",
            "",
        ),
    ]
}

/// Commands matching `query`, best first: every whitespace-separated term
/// must occur in the name, group, English words or key; names that start
/// with the query, then groups, rank first.
pub fn search(cmds: &[Command], query: &str) -> Vec<usize> {
    let q = query.trim().to_lowercase();
    if q.is_empty() {
        return (0..cmds.len()).collect();
    }
    let terms: Vec<&str> = q.split_whitespace().collect();
    let mut hits: Vec<(u8, usize)> = cmds
        .iter()
        .enumerate()
        .filter_map(|(i, c)| {
            let name = c.name.to_lowercase();
            let alias = c.alias.to_lowercase();
            let group = c.group.to_lowercase();
            let key = c.key.to_lowercase();
            let hay = format!("{name} {alias} {group} {key}");
            if !terms.iter().all(|t| hay.contains(t)) {
                return None;
            }
            let rank = if name.starts_with(&q) || alias.starts_with(&q) {
                0
            } else if alias.split_whitespace().any(|w| w.starts_with(terms[0])) {
                1
            } else if group.starts_with(terms[0]) {
                2
            } else {
                3
            };
            Some((rank, i))
        })
        .collect();
    hits.sort();
    hits.into_iter().map(|(_, i)| i).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_command_round_trips_and_codes_are_unique() {
        let cmds = all();
        let mut codes: Vec<String> = cmds.iter().map(|c| c.cmd.code()).collect();
        for c in &cmds {
            assert_eq!(Cmd::parse(&c.cmd.code()), Some(c.cmd), "{}", c.name);
        }
        codes.sort();
        codes.dedup();
        assert_eq!(codes.len(), cmds.len());
        // Every quick-ring action is in the palette.
        for a in QuickAction::ALL {
            assert!(cmds.iter().any(|c| c.cmd == Cmd::Quick(a)), "{a:?} missing");
        }
    }

    #[test]
    fn search_finds_by_chinese_english_group_and_key() {
        let cmds = all();
        let first = |q: &str| cmds[search(&cmds, q)[0]].name;
        assert_eq!(first("inten"), "仅绘制强度范围内");
        assert_eq!(first("强度"), "仅绘制强度范围内");
        assert_eq!(first("thick"), "着色：标签 / 厚度 / 曲率");
        assert_eq!(first("next image"), "下一个图像");
        assert!(search(&cmds, "3d").len() >= 4);
        assert!(search(&cmds, "zzzz").is_empty());
        assert_eq!(search(&cmds, "").len(), cmds.len());
        // All terms must match.
        assert!(search(&cmds, "save topology").is_empty());
    }
}

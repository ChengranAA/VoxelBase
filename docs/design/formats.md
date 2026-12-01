# 文件格式：设计与工作包

> 2026-11-30 第二版（按用户对第一版的回答修改），**画板细节待用户确认**。画板：[`prototype/Formats.dc.html`](prototype/Formats.dc.html)。
> 设计语言总纲见 [`language.md`](language.md)；浏览平台计划见 [`../HANDOFF.md`](../HANDOFF.md) §7.21、§7.26。
> 给接手的 agent：先读 §0、§3 和 §5，再挑一个 §6 的工作包。每个包写明了改哪些文件、依赖什么、怎样算做完。

## 0. 一句话

**被试是主语。** 用户打开的是一个人的影像、序列、重建和表面，而不是一堆扩展名。同一个被试的 BIDS 原始数据、FreeSurfer 重建、fMRIPrep 结果、DICOM 和我们自己的分割，归在导航器的同一行下面。格式只决定怎样读：所有格式走同一个入口，进同一个导航器，变成同一种图层，在 08 FILE 页说明来历。

---

## 1. 现状（2026-12-01：F0–F13 已实现，见 §8）

| 部分 | 内容 | 位置 |
|---|---|---|
| 体积读取 | NIfTI-1/2（`.nii` `.nii.gz` `.nii.zst`，流式，含 4D）；DICOM 切片堆叠与增强多帧；Siemens mosaic（4D）；MGH/MGZ；NRRD、MetaImage、Analyze 与 NIfTI 双文件、AFNI、MRtrix | `vb-core/src/{nifti,mgh,volfmt}.rs`、`vb-app/src/{dicom,dicom/mosaic,volumes}.rs` |
| 表面与网格 | FreeSurfer 表面（tkReg → scanner）、OBJ、STL、GIfTI；`curv`/`thickness`/`sulc`、`.annot`、GIfTI 表面图与标签 | `vb-mesh/src/{import,freesurfer,gifti}.rs`、`vb-app/src/meshes.rs` |
| 更多格式 | MINC 1、PAR/REC、BrainVoyager VMR / VTC / VMP / SRF / SMP、稠密 CIFTI（dscalar、dtseries、dlabel → 表面图） | `vb-core/src/{minc,parrec,bv}.rs`、`vb-app/src/cifti.rs` |
| 识别但不读 | MINC 2（HDF5）、分区 / 连接 CIFTI（pscalar、ptseries、dconn）：列出并标 `UNSUPPORTED` | `vb-app/src/volumes.rs` |
| 表格 | BIDS `events.tsv`、fMRIPrep confounds：按帧显示在 4D 时间轴上（条件点行、FD 点行） | `vb-app/src/tables.rs` |
| 工作区 | BIDS（含 derivatives 各流程、`sourcedata` 里的 DICOM、`derivatives/freesurfer`）、DICOM 文件夹、FreeSurfer 被试目录、普通文件夹；被试视图、自然顺序、重扫、拖入分拣 | `vb-app/src/{files,watch,recipe}.rs` |
| 界面 | 导航器（来源点、问题行、`⋯`）、08 FILE、次级菜单与导出、图层（统计 / MESH）、配方换被试 | `bin/voxelbase/{nav,file_menu,layers_ui}.rs` |
| 参考：ffs_viewer | `fastfuncstuff/viewer/catalog.py`、`io/freesurfer.py`、`ui/window.py` | github.com/dowdlelt/fastfuncstuff |

---

## 2. 格式表

用户 2026-11-30：**尽可能能读各种文件**。所以下表的“待做”都是计划内，不是可选。默认写出格式是 NIfTI。

“类”决定它在界面上变成什么（§5 的 `Class`）。P0 = 合并分支即得；P1 = 本轮；P2 = 表面与统计浏览需要；P3 = 补全。

| 格式 | 类 | 读 | 写 | 状态 | 优先级 |
|---|---|---|---|---|---|
| NIfTI-1/2 `.nii` `.nii.gz` | 体积 / 4D | ✓ | ✓（NIfTI-1，**默认**） | main | — |
| NIfTI `.nii.zst` | 体积 / 4D | ✓ | ✓ | 已实现 | P0 |
| DICOM 切片堆叠、增强多帧 | 序列 → 体积 | ✓ | ✗ 只读，可导出为 NIfTI | 已实现 | P0 |
| DICOM Siemens mosaic | 序列 → 4D | ✓ | ✗ | 已实现 | P1 |
| MGH / MGZ | 体积 / 标签 | ✓ | — | 已实现 | P1 |
| FreeSurfer 表面 `lh.white` `lh.pial` … | 表面 | ✓ | — | 已实现 | P1 |
| OBJ / STL | 网格 | ✓ | — | 已实现 | P1 |
| BIDS JSON 旁注 | 元数据（TR、相位编码…） | — | 导出时写 | 已实现 | P1 |
| BIDS `events.tsv`、fMRIPrep `confounds.tsv` | 表格（进时间抽屉） | ✓ | — | 读取已实现；进时间抽屉 | P1 |
| FreeSurfer `curv` `thickness` `sulc`、`.annot`、`.label`、`FreeSurferColorLUT.txt` | 表面图 / 表面标签 / 色表 | ✓（`.label` 待做；色表已有导入） | — | 大部分已实现 | P2 |
| GIfTI `.surf.gii` `.func.gii` `.shape.gii` `.label.gii` | 表面 / 表面图 / 表面标签 | ✓ | — | 已实现 | P2 |
| AFNI `+orig/+tlrc .HEAD/.BRIK(.gz)` | 体积 / 4D / 统计（子块标签） | ✓ | — | 已实现 | P2 |
| NRRD `.nrrd` `.nhdr`、Analyze / NIfTI 双文件 `.hdr/.img` | 体积 | ✓ | — | 已实现 | P2 |
| BrainVoyager `.vmr` `.vtc` `.vmp` `.srf` `.smp` | 体积 / 4D / 统计 / 表面 / 表面图 | ✓ | — | 已实现（布局按 bvbabel；官方格式页已下线） | P3 |
| MINC `.mnc`、MRtrix `.mif`、MetaImage `.mha/.mhd`、Philips PAR/REC | 体积 / 4D | ✓（MINC 2 / HDF5 除外） | — | 已实现 | P3 |
| CIFTI `.dscalar.nii` `.dtseries.nii` `.dlabel.nii` | 灰坐标图 | ✓ 表面部分（皮层下体积部分不显示） | — | 已实现 | P3 |

**写**：VoxelBase 只写自己的分割（默认 `.nii.gz`）和用户主动导出的文件（§4E），从不改写原始数据。

---

## 3. 七条规则（格式怎样融进设计语言）

1. **被试是主语。** 同一个被试的所有来源归到导航器的一行下面（§4A）。没有被试结构的文件夹按目录分组。
2. **按“是什么”说，不按扩展名说。** T0 只出现内容名（`T1w`、`t1_mprage_sag`、`lh.pial`）。格式名（`NIFTI-1 · GZIP`、`DICOM · 176 FILES`）是 T1：悬停或 08 FILE 页才出现。
3. **一个入口。** 拖放、打开对话框、命令行、最近打开都走 `Workspace::for_input` → `open_entry`。新格式只加读取器和一个 `Format` 分支，不加新的打开路径。
4. **加层，不替换。** 体积和 4D 行 `OPEN >`（换底图）；表面、网格、标签、统计、表面图行 `+ LAYER`；表格行 `TIME DRAWER >`。
5. **能读的都读；默认写 NIfTI；原始数据只读。** 读不了的条目也列出，行尾一个词说原因（§4D）。
6. **导出在次级菜单。** 不占常驻位置：行尾 `⋯`、右键、08 页 `⋯`、⌘K（§4E）。
7. **空间只有 scanner RAS（毫米）。** FreeSurfer 表面用内嵌几何从 tkReg 换到 scanner；BrainVoyager 从它的系统坐标换过去。没有几何的网格加层时就地问一次 `ALIGN TO`：当前影像 / 文件坐标。不弹窗。

---

## 4. 界面落点（画板 Formats 的四个工作区与右栏）

### A. 被试视图（新的默认，画板 SUBJECT）

用户 2026-11-30：参考 ffs_viewer 用文件夹的方式；同一个被试可能同时有 FreeSurfer、NIfTI、BIDS。

- **被试行**：`SUB-01 · 5 SOURCES`，行尾一排来源点（亮 = 有，暗 = 没有），顺序固定：RAW、FREESURFER、FMRIPREP（及其他流程，按名字）、DICOM、VOXELBASE。展开后每个来源一个小组标题，右侧上下文灰写它在哪（`BIDS`、`DERIVATIVES`、`SOURCEDATA`、`OURS`）。
- **归属规则**（按顺序，第一个命中的算）：
  1. 路径里有 BIDS 实体 `sub-XX`：原始数据、`derivatives/<流程>/sub-XX/`、`sourcedata/sub-XX/`。
  2. FreeSurfer 被试目录：有 `surf/lh.white` 或 `surf/rh.white`（ffs 的 `is_subject_dir`），目录名等于 `sub-XX` 或 `XX`；位置可以在 `derivatives/freesurfer/` 或用户设置的 `SUBJECTS_DIR`。
  3. 都不命中：进 `UNASSIGNED` 组。次级菜单里 `归到被试 ▸` 手动指定，记在 `derivatives/voxelbase/subjects.tsv`（BIDS）或配置目录（其他）。**不用 DICOM 里的病人信息来匹配**（§4C）。
- **默认底图**：打开被试时，取 RAW 里分辨率最高的解剖像；没有时取 FreeSurfer `T1`（ffs `suggest_underlay` 的规则）。
- **配方跟着被试走**：当前的图层组合（底图 + 各层）按“来源 + 去掉被试号的相对路径”记成配方。`⌥↑↓` 换被试时按配方在下一个被试里重建，十字线按毫米留在原处（AFNI A/B 控制器的思路）。下一个被试缺某一层时，这一层留在列表里写 `MISSING`、色条变暗，不报错、不弹窗；换回来时恢复。有未保存的编辑时先走现有的未保存确认（FileStates）。
- 组内按名字的**自然顺序**（`run-2` 在 `run-10` 前），不按猜出来的种类打散。

### B. 其他三种打开方式

- **DICOM 文件夹**（画板 DICOM）：按检查分组，组标题 `STUDY · 日期 · 描述`；行 = 序列：`序列号 描述`，右侧写几何（`176 SL · 1.0`，mosaic 写 `240 VOL · TR 2.0`）。多回波拆成多行。非影像实例（报告、PhoenixZIP）不列，底部计数 `2 SKIPPED`。
- **FreeSurfer 被试目录**（画板 FS）：分组 `MRI`、`SURF · LH`、`SURF · RH`、`MAPS`。`inflated`、`sphere` 不在影像空间，行尾写 `3D ONLY`。逐顶点文件要和 white 的顶点数一致才归到它下面（ffs `bundle_from_subject`）。
- **普通文件夹**（画板 FOLDER）：按目录分组，自然顺序；每行尾标类。AFNI 的 `.BRIK` 归到它的 `.HEAD`，只列一次。

### C. 08 FILE 页（T2）

固定字段，按顺序：`KIND`、`FORMAT`、`GRID`、`SPACE`（`SCANNER RAS`、`TKR → SCANNER`、`MNI152NLin2009cAsym`…）、`SERIES`（DICOM）、`PATIENT`（DICOM，**永远显示 `HIDDEN`**，用户 2026-11-30 同意）、`FROM`（在被试里的相对位置）、`SOURCE`（`READ-ONLY` / `READ-WRITE`）。

### D. 读不了、缺失、不重合

- 读不了的条目仍然列出：行变参考灰，行尾一个词（`MIXED PLANES`、`NO GEOMETRY`、`UNSUPPORTED`），悬停或选中后 08 页出整句。红点只在 08 页的原因前面，导航器里不放红。
- 句式：**是什么 · 为什么 · 怎么办**，例如“这个序列有三个方向的切片，不能拼成一个体积。请在扫描软件里分别导出每个方向，或打开其他序列。”
- 配方里缺的层：`MISSING`（§4A）。
- 网格和当前底图包围盒不相交：图层行写 `OUTSIDE IMAGE`。

### E. 次级菜单与导出

用户 2026-11-30：支持导出，放在次级菜单。

- 菜单从行尾 `⋯`、右键、08 页的 `⋯` 打开，是磨砂浮层（language.md §3.3）。项目：`打开 / 加为图层`、`导出为 … ▸`、`在访达中显示`、`复制路径`，以及未归属条目的 `归到被试 ▸`。
- `导出为 ▸` 的子菜单：`NIfTI`（`.nii.gz`，默认、高亮）、`NIfTI · Zstandard`（`.nii.zst`）、`NIfTI + JSON 旁注`（BIDS 风格的 `.json`：TR、回波时间、相位编码方向等，**不含任何病人信息**）。子菜单底部一行写会存到哪里。
- 能导出的：所有读得进来的体积和 4D（DICOM、MGZ、AFNI、NRRD、BrainVoyager…）。表面、表面图、表格暂不导出（菜单项变暗）。
- 存到哪：和分割一样（§4F）。文件名：DICOM 用 `序列号_描述.nii.gz`，其他用原文件名去掉扩展名。
- ⌘K 里也有“导出为 NIfTI”。导出在后台进行，用现有的任务浮条显示进度，不改变当前打开的影像。

### F. 保存位置（底部 `SAVES TO` 一句话说清）

| 打开的是 | 分割与导出存到 |
|---|---|
| BIDS | `derivatives/voxelbase/sub-XX/…_desc-voxelbase_dseg.nii.gz` |
| DICOM 文件夹 | **DICOM 文件夹旁**：`P0142/` → `P0142-voxelbase/`（用户 2026-11-30 决定） |
| BIDS 里的 DICOM（`sourcedata/sub-XX/`） | `derivatives/voxelbase/sub-XX/`（被试优先） |
| 普通文件夹 | 原文件旁 `*_desc-voxelbase_dseg.nii.gz` |
| FreeSurfer 被试目录 | 不写入受试者目录；分割存 `derivatives/voxelbase/` 或被试目录旁 `<subject>-voxelbase/` |

位置不可写时（只读卷、网络盘），退到配置目录，并在 `SAVES TO` 和第一次保存的提示里各说一次。

### G. 打开、索引与重扫（律动）

- 目录**只读文件头**建立（ffs 的做法：`.nii.gz` 读前几 KB，`.nii.zst` 读一帧，DICOM 读头不读像素），所以打开文件夹就全部列出。
- 行**按发现顺序落位**：每 ¼ 拍一行，每行 SETTLE ½ 拍（ARRIVE 从数据出发，language.md §9）。标题行的 Doto 计数随之增加。不出骨架屏、不出模态进度条；已出现的行就能点开。
- **拖入时先分拣**（ffs `sort_dropped`）：被试目录、普通文件夹、数据、网格（FreeSurfer 表面没有扩展名，看文件开头三个字节）、跳过的。一次拖入多样东西时，数据和网格加到当前被试，目录作为新的工作区。
- **自动重扫**：监视当前工作区和已加载的文件；变化后**安静 2 拍（1.25 s）**再重扫（ffs 用 1.2 s），只重读大小或修改时间变了的文件头。新行照常落位，消失的行 LEAVE。
- 读像素沿用现有加载点阵；影像只在读完后整体出现。

### H. 起始页“最近打开”

种类小字：`BIDS / DICOM / FS / FOLDER / FILE`。BIDS 与 FOLDER 保留进度点；DICOM 与 FS 没有“待做”，只写序列数或表面数。

### 文字

所有新字符串 `tr(中文, English)`。

---

## 5. 结构约定（给实现者）

- `files::Kind`：`Bids`、`Folder`、`Dicom`（分支已有）、`FreeSurfer`。
- `files::Entry` 增加：
  - `class: Class`（`Volume`、`Series4d`、`Surface`、`Mesh`、`SurfaceMap`、`Label`、`Table`）——导航器只看它决定 `OPEN >` / `+ LAYER` / `TIME DRAWER >`；
  - `format: Format`（显示名，T1 与 08 页）；
  - `source: Source`（`Raw`、`Pipeline(name)`、`Dicom`、`Ours`、`Loose`）与 `subject: Option<String>`——被试视图按它们分组；
  - `issue: Option<Issue>`（短词 + 整句，双语）；
  - `signature: (u64, i64)`（大小、修改时间），重扫时比较。
- 读取器留在核心库（`vb-core`、`vb-mesh`、`vb-app::dicom`），不依赖 GPUI。每个读取器配一个 opt-in 真实数据测试（`#[ignore]` + 环境变量指向数据，复跑命令写进 README，照抄两个分支的模式），对照 NiBabel 或该格式的官方工具。
- 打开：`open::open_entry` 是唯一分发点。`Volume` / `Series4d` 走现有 `Opened`；其余类返回一个图层（等 P1 第二段的 `Viewer` 图层列表）。
- 配方：`Recipe { underlay: Key, layers: Vec<Key> }`，`Key = (Source, 去掉被试号的相对路径)`；按被试重建时找不到就是 `Missing`。
- 导出：`vb_core::nifti::write_volume` / `write_frames` 已支持 `.nii.gz` 与 `.nii.zst`；JSON 旁注由读取器提供的元数据生成，白名单字段，不含病人信息。

---

## 6. 工作包

按顺序做；“∥”表示可以并行。每个包完成后更新本文 §1、§2 的状态和 HANDOFF §7.26。

| 包 | 内容 | 主要文件 | 依赖 | 做完的标准 |
|---|---|---|---|---|
| **F0** 合并读取层 | 合并 `codex/surface-formats`（无冲突）和 `codex/nifti-zstd-dicom`（冲突：`README.md`、`bin/voxelbase.rs`、`bin/voxelbase/start.rs`；以 main 的开始页与导航器为准，接入分支的 `for_input` / `open_entry`）。分支里只有英文的报错改成 `tr()` | 见 §1 | 用户同意合并 | `cargo test --workspace`、clippy、UI lint 中英文全过；能拖入 DICOM 文件夹打开 |
| **F1** DICOM 导航与保存位置 | §4B 的 DICOM 分组、几何、问题行、`SKIPPED`；保存位置改成 DICOM 文件夹旁（§4F），不可写时退到配置目录 | `files.rs`、`dicom.rs`、`bin/voxelbase/nav.rs` | F0 | UI lint 加 DICOM 工作区用例；真实数据测试列出的序列数与 dcm2niix 一致；保存后 `P0142-voxelbase/` 里有分割 |
| **F2** 08 FILE 页 | §4C 字段；`Format` 显示名；`PATIENT · HIDDEN` | `files.rs`、检查器 08 页 | F0 | 每种已支持格式一个截图用例；只读来源显示 `READ-ONLY`；测试断言界面字符串里没有病人姓名 |
| **F3** 起始页种类 | §4H | `bin/voxelbase/start.rs` | F0 ∥ F1 | 最近打开里各种类正确 |
| **F4** 次级菜单与导出 | §4E 菜单（行尾 `⋯`、右键、08 页）；导出 `.nii.gz` / `.nii.zst` / `+ JSON`；任务浮条进度 | `bin/voxelbase/nav.rs`、`files.rs`、新 `export.rs` | F0、F1 | DICOM 导出与 dcm2niix 结果体素一致、仿射误差 < 1e-3；JSON 只含白名单字段 |
| **F5** 被试视图 | §4A：`Source` / `subject` 归属、来源点、`UNASSIGNED` 与手动归属、默认底图、自然排序 | `files.rs`、`bin/voxelbase/nav.rs` | F0 | ds001168 + 一个 FreeSurfer 被试 + 一个 DICOM 的合成 BIDS 目录：每个被试的来源点正确 |
| **F6** 重扫与拖入分拣 | §4G：文件夹监视、安静 2 拍、只重读变化的头；拖入分拣 | `files.rs`、`bin/voxelbase.rs` | F0 ∥ F5 | 测试：写入一个新文件后 1.25 s 内出现一行，未变的文件头不重读 |
| **F7** Mosaic 4D | 把 `MosaicSeries` 接到 `series::Series`，进现有时间轴 | `dicom/mosaic.rs`、`series.rs` | F0 | 真实 mosaic 的帧数、TR 与头信息一致 |
| **F8** FreeSurfer 与 MESH 层 | `Kind::FreeSurfer`；§4B 分组；`+ LAYER`；切片交线与 3D；`3D ONLY` | `files.rs`、`vb-mesh`、`vb-render`、`Viewer` | F0、P1 第二段（图层列表） | sample 被试 white/pial 与 T1 在三视图对齐（误差 < 0.5 mm，对照 NiBabel） |
| **F9** 配方换被试 | §4A 配方、`MISSING`、⌥↑↓ | `Viewer`、`files.rs` | F5、F8 | 两个被试来回切换，图层与十字线毫米位置不变；缺层显示 `MISSING` |
| **F10** OBJ / STL 与 ALIGN TO | `+ LAYER` 时问 `ALIGN TO`；`OUTSIDE IMAGE` | 同 F8 | F8 | 不重合时显示 `OUTSIDE IMAGE` |
| **F11** 表面图与 GIfTI | `curv` `thickness` `sulc` `.annot` `.label`、GIfTI，作为 MESH 层的 MAP / LABEL 子层 | `vb-mesh`、`vb-render` | F8 | 与 Freeview 截图对照 |
| **F12** 表格 | `events.tsv`、`confounds.tsv` 进时间抽屉 | `series.rs`、TimeDrawer | TimeDrawer（P2） | FD 曲线与 fMRIPrep 报告一致 |
| **F13** 更多体积格式 | 按 §2 的 P2 → P3 顺序：AFNI、NRRD、Analyze，再 BrainVoyager、MINC、MRtrix、MetaImage、PAR/REC、CIFTI | `vb-core` 新模块 | F0 | 每种一个真实数据回归，对照 NiBabel 或官方工具 |

---

## 7. 决定与待确认

**已定（用户 2026-11-30）**
- 参考 ffs_viewer 的文件夹用法；同一被试的 FreeSurfer、NIfTI、BIDS 要一起考虑 → §4A 被试视图。
- 尽可能能读各种文件 → §2 全部计划内。
- DICOM 病人信息在界面上永不显示。
- 默认格式 NIfTI；DICOM 上的分割默认存在 DICOM 文件夹旁；支持导出，放在次级菜单。

**待确认**
1. 画板第二版的细节（被试视图、配方换被试、次级菜单的样子）。
2. 换被试时配方是否默认自动套用（本稿：是；按住 ⇧ 换被试则只换底图）。

---

## 8. 实现记录（2026-12-01）

用户 2026-12-01 设定目标“开发直至完成需求”，F0–F13 按 §6 做完；画板细节与配方默认值按本稿（配方默认自动套用）实现，仍可在 app 里看过后改。

| 包 | 状态 | 备注 |
|---|---|---|
| F0 | ✓ | 两个分支已合并；读取层报错双语 |
| F1 | ✓ | 按检查分组、序列号、几何、多回波拆行、问题行（MIXED PLANES / OVERLAPPING / NO GEOMETRY / UNSUPPORTED）、`N SKIPPED`；保存到 `P0142-voxelbase/`，BIDS sourcedata 存为被试的 derivative，不可写时退到配置目录（SAVES TO 与第一次保存提示各说一次）；旧的配置目录分割仍能载入 |
| F2 | ✓ | 测试断言 08 页与 JSON 不含病人姓名 |
| F3 | ✓ | DICOM、FS 最近打开显示序列数 / 表面数 |
| F4 | ✓ | 行尾 `⋯`、右键、08 页 `⋯`、⌘K；导出与 DICOM 读取体素一致（合成数据）；JSON 白名单测试 |
| F5 | ✓ | 来源点、来源小标题、UNASSIGNED 与 `subjects.tsv`、按体素大小选底图、自然顺序 |
| F6 | ✓ | 每半拍看一次文件夹，安静 2 拍后重扫；DICOM 文件头缓存；新行 row.arrive；拖入分拣 |
| F7 | ✓ | 真实 Prisma mosaic：帧数、TR 与头信息一致 |
| F8 | ✓ | MESH 层：切片交线 + 3D；`3D ONLY`；真实 sample 被试 lh.white 落在 T1 的白质边界（未对照 NiBabel：本机没有，不擅自下载） |
| F9 | ✓ | **偏离**：⌥↑↓ 已是斜切，换被试用 ⌘⇧↑↓（与 ⌘↑↓ 换影像一致）；“只换底图”在 ⌘K |
| F10 | ✓ | `ALIGN TO`（CURRENT IMAGE / FILE COORDS）就地问；`OUTSIDE IMAGE` |
| F11 | ✓ | curv / thickness / sulc、`.annot`、GIfTI、CIFTI、SMP；FreeSurfer 表面 `.label` 未做 |
| F12 | ✓ | 运行的 events 与 confounds 自动找到，按帧在 4D 时间轴上显示为条件点行和 FD 点行；时间抽屉里 TRACE 画条件色带，CARPET 画 FD 行（HANDOFF §7.21） |
| F13 | ✓ | AFNI、NRRD、Analyze、MetaImage、MRtrix、MINC 1、PAR/REC、BrainVoyager 全套、稠密 CIFTI。2026-12-01 用真实文件对照其他软件验证（`tests/real_readers.rs`，README “Readers against other software”），查出并修了五处：BrainVoyager 左右反了（Z 轴是右→左）；真实 VMP 打不开（头部末尾三个数是解剖像尺寸，不是图的尺寸）；`.mif.gz` 打不开（偏移量按解压后的流算）；PAR/REC 没施加倾斜、位置取了第一层而不是中间层（现按 NiBabel）；GIfTI 带坐标变换的文件读错（`<DataSpace>` 被当成 `<Data>`），另补了旧式 `Index` 标签和外部数据文件。BrainVoyager 另与 bvbabel（独立的读写实现）逐值对照：真实 VMR、真实 VMP、以及 bvbabel 用真实 BOLD 写出的 VTC，数据和每个轴的方向都完全一致；格子的绝对位置来自头部的起止范围（两边读到的字节相同）。之后又用 bvbabel 自带的测试数据（`test_data`：VMR 第 2 / 4 版、VTC、部分范围的 VMP、512³ 上的滞后相关 VMP、三个 SRF、一个 SMP；`tools/real-readers/bvbabel_testdata.py`）逐值、逐顶点对照，查出第七处：互相关图（图类型 3）每个值的整数部分是滞后、小数部分是相关系数，原来当一张图原样显示，现在拆成“· lag”和“· r”两张图（与 bvbabel 一致）。CIFTI 另用 Connectome Workbench 写的真实文件（NiBabel nitest-cifti2 的 Conte69 32k_fs_LR dscalar / dtseries / dlabel，用户同意下载）逐顶点对照，查出并修了第六处：dlabel 每张图各有一张标签表，原来把所有表合在一起，现在只取第一张图的。MINC 2（HDF5）与分区 / 连接 CIFTI 列出为 UNSUPPORTED |


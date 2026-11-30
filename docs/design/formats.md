# 文件格式：设计与工作包

> 2026-11-30 起草，**设计待用户确认**。画板：[`prototype/Formats.dc.html`](prototype/Formats.dc.html)。
> 设计语言总纲见 [`language.md`](language.md)；浏览平台计划见 [`../HANDOFF.md`](../HANDOFF.md) §7.21。
> 给接手的 agent：先读 §0 和 §5，再挑一个 §6 的工作包。每个包写明了改哪些文件、依赖什么、怎样算做完。

## 0. 一句话

**用户打开的是“影像、序列、受试者、表面”，不是“扩展名”。** 格式决定怎样读，不决定界面长什么样：所有格式都走同一个入口，进同一个导航器，变成同一种图层，在同一张 08 FILE 页上说明来历。

---

## 1. 现状（2026-11-30）

| 来源 | 内容 | 位置 |
|---|---|---|
| main | NIfTI-1/2 读（`.nii` `.nii.gz`，流式，含 4D）、NIfTI-1 写；BIDS 与普通文件夹工作区 | `vb-core/src/nifti.rs`、`vb-app/src/files.rs` |
| 分支 `codex/nifti-zstd-dicom`（未合并） | `.nii.zst` 读写；DICOM 普通切片堆叠与增强多帧读入为 3D 体积；导航器按序列列出 DICOM；分割存到配置目录 `dicom-labels`；Siemens mosaic 4D 的库接口（未接主程序） | `vb-core/src/nifti.rs`、`vb-app/src/dicom.rs`、`dicom/mosaic.rs`、`files.rs`（`Kind::Dicom`、`scan_dicom`、`for_input`）、`open.rs`（`open_entry`） |
| 分支 `codex/surface-formats`（未合并） | FreeSurfer 二进制表面、MGH/MGZ、OBJ、STL 的库读取；`FreeSurferSubject::open` 发现受试者目录里的表面与体积。全部未接界面 | `vb-core/src/mgh.rs`、`vb-mesh/src/import.rs`、`vb-mesh/src/freesurfer.rs` |

两个分支的读取层已经可用并有真实数据回归。缺的是**界面**：格式进来以后用户看到什么、怎样选、出错怎样说。这份文档补的就是这一层。

---

## 2. 格式表

“类”决定它在界面上变成什么。P0 = 合并分支即得；P1 = 本轮界面工作；P2 = 表面浏览需要；P3 = 借鉴别家工具时再做。

| 格式 | 类 | 读 | 写 | 状态 | 优先级 |
|---|---|---|---|---|---|
| NIfTI-1/2 `.nii` `.nii.gz` | 体积 / 4D | ✓ | ✓（NIfTI-1） | main | — |
| NIfTI `.nii.zst` | 体积 / 4D | ✓ | ✓ | 分支 | P0 |
| DICOM 切片堆叠、增强多帧 | 序列 → 体积 | ✓ | ✗（只读） | 分支 | P0 |
| DICOM Siemens mosaic | 序列 → 4D | 库 | ✗ | 分支 | P1 |
| MGH / MGZ | 体积 / 标签 | 库 | — | 分支 | P1 |
| FreeSurfer 表面 `lh.white` `lh.pial` … | 表面 | 库 | — | 分支 | P1 |
| OBJ / STL | 网格 | 库 | — | 分支 | P1 |
| FreeSurfer 逐顶点 `curv` `thickness` `sulc` | 表面图 | — | — | 待做 | P2 |
| FreeSurfer `.annot`、`FreeSurferColorLUT.txt` | 表面标签 / 色表 | — | — | 待做 | P2 |
| GIfTI `.surf.gii` `.func.gii` `.label.gii` | 表面 / 表面图 / 表面标签 | — | — | 待做 | P2 |
| AFNI `+orig/+tlrc .HEAD/.BRIK(.gz)` | 体积 / 4D / 统计 | — | — | 待做 | P3 |
| BrainVoyager `.vmr` `.vtc` `.vmp` `.srf` | 体积 / 4D / 统计 / 表面 | — | — | 待做 | P3 |
| NRRD、Analyze `.hdr/.img`、MINC | 体积 | — | — | 待做 | P3 |
| CIFTI `.dscalar.nii` `.dtseries.nii` | 灰坐标图 | — | — | 待做 | P3 |
| BIDS `events.tsv`、`confounds.tsv` | 表格（时间抽屉） | — | — | 待做 | 随 TimeDrawer |

**写**：VoxelBase 只写自己的分割（NIfTI `.nii.gz`，或用户选择的 `.nii.zst`），不改写任何原始数据。DICOM、FreeSurfer 受试者目录、别家格式一律只读。

---

## 3. 六条规则（格式怎样融进设计语言）

1. **按“是什么”说，不按扩展名说。** T0 只出现内容名（`T1w`、`t1_mprage_sag`、`lh.pial`）。格式名（`NIFTI-1 · GZIP`、`DICOM · ENHANCED`）是 T1：悬停导航器行或打开 08 FILE 页才出现。
2. **一个入口。** 拖放、打开对话框、命令行、最近打开都走 `Workspace::for_input` → `open_entry`。新格式只加读取器和一个 `Format` 分支，不加新的打开路径。
3. **四种工作区，一个导航器。** `BIDS`、`FOLDER`、`DICOM`、`FREESURFER`（受试者目录）。导航器标题行的反色小标签写工作区种类，其余结构不变（Files 画板）。文件夹里混有多种格式时就是 `FOLDER`，每行按类分组。
4. **加层，不替换。** 体积行“打开”（换底图）；表面、网格、表面图、标签行“加为图层”（进 01 LAYERS，种类 MESH / MAP / LABEL）。行尾的动作字随之是 `OPEN >` 或 `+ LAYER`。
5. **原始数据只读，保存去哪一句话说清。** 只读来源在 08 FILE 页写 `SOURCE · READ-ONLY`；导航器底部的 `SAVES TO` 写真实位置（BIDS `derivatives/voxelbase/`，DICOM 配置目录 `dicom-labels/`，文件夹为同目录）。
6. **空间只有一个。** 一切进 scanner RAS（毫米）。FreeSurfer 表面用内嵌几何从 tkReg 换到 scanner；没有几何的网格（OBJ / STL、缺几何的表面）加层时就地问一次 `ALIGN TO`：当前影像 / 文件坐标。不弹窗，问题写在 + LAYER 下面的一行里。

---

## 4. 界面落点（画板 Formats 的五块）

### A. 导航器（T2）

- 标题行：`FILES` + 工作区种类反色标签（BIDS / FOLDER / DICOM / FS）。
- DICOM：按检查（study）分组，组标题 `STUDY · 日期 · 描述`。行 = 序列：`序列号 描述`，右侧上下文灰写几何（`176 SL · 1.0 MM`，mosaic 写 `240 VOL · TR 2.0`），4D 行用 Files 里已有的帧点。多回波拆成多行（`ECHO 1`、`ECHO 2`）。
- 读不了的序列**仍然列出**，行变成参考灰，行尾写原因一词（`MIXED PLANES`、`NO GEOMETRY`、`COMPRESSED · UNSUPPORTED`），悬停出完整的一句（FileStates 的“问题就地显示”）。非影像实例（报告、PhoenixZIP）不列，底部计数 `2 SKIPPED`。
- FreeSurfer：分组 `MRI`、`SURF · LH`、`SURF · RH`、`MAPS`（P2）。行尾标类：`VOL` `LABEL` `MESH` `MAP`。
- 混合文件夹：按目录分组（与现在一致），行尾标类。

### B. 打开与索引（律动）

- 拖入或打开一个 DICOM 文件夹时，读头信息在后台进行，**行按发现顺序出现**（ARRIVE 从数据出发，见 language.md §9），标题行的 Doto 计数逐个增加；不出骨架屏、不出模态进度条。
- 头信息读完前可以点已出现的行打开。
- 读像素用现有的加载点阵；影像只在读完后整体出现（影像不动）。

### C. 08 FILE 页（T2）

固定字段，按顺序：`KIND`（体积 / 4D / 表面 / 网格 / 标签）、`FORMAT`（`NIFTI-1 · ZSTD`、`DICOM · 176 FILES`、`MGZ`、`FS SURFACE`）、`GRID`（尺寸与体素）、`SPACE`（`SCANNER RAS` 或 `TKR → SCANNER`）、`SOURCE`（路径；只读时加 `READ-ONLY`）、`SAVES TO`。DICOM 另有 `SERIES`（序列号 + 描述）与 `PATIENT`（**默认隐藏**，只显示 `ANONYMISED` 或 `HIDDEN`，见 §7 问题 3）。

### D. 加为图层

- 表面行点 `+ LAYER`：进 01 LAYERS 成为 MESH 层（Layers 画板第 5 行）。white 实线、pial 点线，切片上画交线，3D 里同样可见。
- 需要对齐时，按钮下方一行：`ALIGN TO  [CURRENT IMAGE]  [FILE COORDS]`。选过一次记住（按文件）。
- 网格与当前底图的空间明显不重合时（包围盒完全不相交），行尾写 `OUTSIDE IMAGE`，不静默画到看不见的地方。

### E. 起始页“最近打开”

每项左侧的种类小字由 `FOLDER / BIDS` 扩成 `BIDS / FOLDER / DICOM / FS / FILE`；进度点含义不变（已编辑、有标签、待做）。DICOM 与 FS 没有“待做”概念时只显示序列数或表面数。

### 文字

所有新字符串 `tr(中文, English)`。错误句式：**是什么 · 为什么 · 怎么办**，例如“这个序列有三个方向的切片，不能拼成一个体积。请单独打开每个方向。”

---

## 5. 结构约定（给实现者）

- `files::Kind` 增加 `Dicom`（分支已有）和 `FreeSurfer`；`files::Entry` 增加 `class: Class`（`Volume`、`Series4d`、`Surface`、`Mesh`、`SurfaceMap`、`Label`）和 `format: Format`（显示用，T1 / 08 FILE）。导航器只依赖 `Class` 决定 `OPEN >` / `+ LAYER`。
- 读取器留在核心库（`vb-core`、`vb-mesh`、`vb-app::dicom`），不依赖 GPUI；每个读取器配一个 opt-in 真实数据测试（`#[ignore]` + 环境变量指向数据，复跑命令写进 README，模式照抄两个分支）。
- 打开：`open::open_entry` 是唯一分发点；`Class::Volume`/`Series4d` 走现有 `Opened`；其余类返回一个图层（等 P1 第二段的 `Viewer` 图层列表）。
- 不可读的条目也是 `Entry`，带 `issue: Option<Issue>`（短词 + 整句，双语）。

---

## 6. 工作包

按顺序做；同一行的 ∥ 可以并行。每个包完成后更新本文 §1、§2 的状态和 HANDOFF。

| 包 | 内容 | 主要文件 | 依赖 | 做完的标准 |
|---|---|---|---|---|
| **F0** 合并读取层 | 合并 `codex/surface-formats`（无冲突）和 `codex/nifti-zstd-dicom`（冲突：`README.md`、`bin/voxelbase.rs`、`bin/voxelbase/start.rs`；以 main 的开始页与导航器为准，接入分支的 `for_input` / `open_entry`）。分支里只有英文的报错改成 `tr()` | 见 §1 | 用户同意合并 | `cargo test --workspace`、clippy、UI lint 中英文全过；能拖入 DICOM 文件夹打开 |
| **F1** 导航器 · DICOM | §4A 的 DICOM 分组、几何上下文、问题行、`SKIPPED` 计数；§4B 按发现顺序出行 | `files.rs`、`bin/voxelbase/nav.rs` | F0 | UI lint 加 DICOM 工作区用例；问题行悬停有整句；真实数据测试列出的序列数与 dcm2niix 一致 |
| **F2** 08 FILE 页 | §4C 字段；`Format` 显示名 | `files.rs`、检查器 08 页 | F0 | 每种已支持格式各一张截图用例；只读来源显示 `READ-ONLY` |
| **F3** 起始页种类 | §4E | `bin/voxelbase/start.rs` | F0 ∥ F1 | 最近打开里 DICOM / FS 项种类正确 |
| **F4** Mosaic 4D | 把 `MosaicSeries` 接到 `series::Series`，进现有 4D 时间轴 | `dicom/mosaic.rs`、`series.rs` | F0 | 真实 mosaic 打开后时间轴帧数、TR 与头信息一致 |
| **F5** FreeSurfer 工作区 + MESH 层 | `Kind::FreeSurfer`；§4A 分组；§4D `+ LAYER` 与 `ALIGN TO`；切片交线与 3D | `files.rs`、`vb-mesh`、`vb-render`、`Viewer` | F0、P1 第二段（图层列表） | sample 受试者 white/pial 与 T1 在三视图对齐（误差 < 0.5 mm，对照 NiBabel） |
| **F6** OBJ / STL 加层 | 同 F5 的 `+ LAYER`，默认问 `ALIGN TO` | 同上 | F5 | 不重合时显示 `OUTSIDE IMAGE` |
| **F7** 表面图与标签 | `curv` `thickness` `sulc` `.annot`、GIfTI；作为 MESH 层的 MAP / LABEL 子层，用叠加色图 | `vb-mesh`、`vb-render` | F5 | 与 Freeview 截图对照 |
| **F8** 别家体积格式 | AFNI BRIK/HEAD、BrainVoyager VMR/VTC/VMP、NRRD、Analyze | `vb-core` 新模块 | F0 | 每种一个真实数据回归 |

---

## 7. 待用户确认

1. 本文 §3 六条规则与画板 Formats 的方向。
2. P3（F8）里哪些格式真正要用：AFNI、BrainVoyager、NRRD、Analyze、MINC、CIFTI。
3. DICOM 的病人信息：建议界面上**从不显示**姓名、生日等，只显示序列描述与日期；08 FILE 写 `PATIENT · HIDDEN`。
4. 从 DICOM 分割后保存：默认存配置目录（分支现状），还是在 DICOM 文件夹旁边建 `voxelbase/` 子目录。
5. 是否提供“DICOM → NIfTI 导出”（T3 命令），还是只读不转。

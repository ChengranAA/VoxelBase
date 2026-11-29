# VoxelBase 交接文档（新对话从这里开始）

> 最后更新：2026-11-29，分支 `main`（原来的 C 版本 `main` 保存在 `legacy` 分支）。
> 新的 Claude 对话：先读本文件，再按需读 `docs/DESIGN.md`（各功能的实现细节）和 `docs/design/`（设计研究、变量、原型）。

---

## 0. 接手清单

1. 读完本文件的 §1（工作方式）和 §2（设计原则）。这两节比代码重要：所有界面决定都由它们来判断。
2. 当前要做的事在 §7。§7.1 是已经确定的下一步，可以直接开始。
3. 设计画布：https://claude.ai/artifact/4AE1LK3kkk8nqAsf5p2Qz1 （VoxelBase · Nothing-style redesign）。
   - 仓库里的副本在 `docs/design/prototype/`，与 2026-11-29 的版本 14 一致。
   - 画布是最新来源；若两者不同，以画布为准，并把副本更新进仓库。
   - 副本中的 `/_blob/...` 图片只在画布里能显示（真实数据截图）。
4. 检查环境：`cargo test --workspace` 应全部通过；`cargo clippy --workspace --all-targets` 无警告。

---

## 1. 和用户的工作方式（必须遵守）

- **先设计，后实现。** 需要设计的东西先画到上面的设计画布，用户同意后才改代码。原话："需要设计的，先把设计加入artifacts，我同意后再实现"。
- **流程问题要汇报。** 实现过程中发现不顺手（不 ergonomic）的流程，可以自己改，但必须在回复里告诉用户改了什么、为什么。
- **窗口保持原生。** 只把标题栏颜色和主界面统一，不做自绘窗口。
- **默认用中文回复。** 界面里的标签用英文大写等宽字，内容（标签名、说明、记录）用中文。
- **Git：**
  - 在 `main` 上开发、提交并推送；没有要求就不开 PR。
  - 2026-11-29 用户同意把 Rust 版合并进 `main`；原来的 C 版本 `main` 保存在 `legacy` 分支；`claude/rust-fmri-viewer-8031gh` 是合并前的开发分支，不再使用。
  - 提交信息和代码里不写模型名。
- **用户邮箱是私有信息。** 不要写进任何文件或外部请求。

---

## 2. 设计原则

### 2.1 总原则

- **"我们的软件可以不是最好用的，但一定要是最好看的。"**
- **影像是主角，界面只在被需要的那一刻出现。** 每个元素都要回答一个问题：它现在需要被看见吗？不需要的就下沉一层。
- **借鉴 Nothing 的设计语言："少打扰，多意义"。** 详见 `docs/design/nothing-study.md`。具体做法：
  - 单色界面；
  - 点阵字；
  - 等宽大写标签；
  - 磨砂层次；
  - 功能性审美。

### 2.2 颜色与材质（`docs/design/tokens.json`，代码在 `src/bin/voxelbase/ui.rs`）

**底色与面板**
- 墨黑底 `#040404`，叠一层 24px 的淡点阵网格。
- 面板色：
  - `SURFACE` `#0A0A0A`：输入框与读数；
  - `PANEL` `#181818`；
  - `FROSTED` `#131313`：磨砂面板。

**文字**
- `TEXT` `#F4F4F4`；
- 次级文字依次为 `#B1B3B3`、`#9B9D9D`、`#858787`。

**颜色只留给数据**
- 当前工具、选中项都用"纸白底 + 墨黑字"的反色表示。
- **黄 `#FFC700` 只用于"保存"这一个主操作。**
- **红 `#C8102E` 只以圆点出现，不作文字颜色。** 用在：
  - 在线；
  - 当前视图；
  - 点名给我；
  - 问题；
  - 旋钮；
  - 十字线。

**材质**
- 磨砂：GPUI 没有 shader 和背景滤镜，所以由我们自己做背景模糊（`vb_app::backdrop`）。
- 固定面板下面只有墨黑底，模糊后仍是墨黑，所以直接用纯色 `#131313`。
- 不用高光和重投影，只用 1px 细线边框。

**字体**（SIL OFL，内嵌在 `assets/fonts`）
- Geist：正文；
- Geist Mono：大写标签和按钮，逐字排版模拟 0.08em 字距；
- Doto bold：点阵数字；Doto 的小数点改用 Geist 的 "." 来画圆点。

**影像永不被遮挡。** 影像区域里除十字线外不放常驻文字。

### 2.3 信息分级（画板 Hierarchy、Audit、Calm、States）

现状审视时数到 83 个同时可见的元素。目标是静止时不超过 18 个可读元素，强调色只有 1 个（保存）。

| 层级 | 何时出现 | 放什么 |
|---|---|---|
| T0 常驻 | 始终 | 影像与十字线；字标与文件名最后一段；工具栏图标（不带字母）；当前标签色块与笔刷尺寸；保存按钮（未保存时角上一个点）；协作 Glyph |
| T1 悬停 | 停留 250ms 后淡入，移开即消失 | 视图标题条的位置、倍率、FIT；文件完整路径与几何；工具名与快捷键；Glyph 的说明；导航器行的大小或 OPEN >；时间轴点的帧信息 |
| T2 展开 | 点击展开，一次只展开一处，点外面即收起 | 检查器分页（一次一页）；导航器（` 键，默认关）；记录板、冲突、拓扑、分层参数；4D 模式与采样集；快捷环 |
| T3 命令 | ⌘K | 撤销/重做、导入导出、标签操作、GPU 信息、全部快捷键；后台任务只在进行时以浮条出现 |

**三条规则**
1. 静止时不超过 18 个可读元素。
2. 同一件事只说一次：保存状态只在保存按钮上，协作状态只在 Glyph 里。
3. 溢出不靠截断：标题条按优先级逐项隐藏（位置 → 刻度 → FIT），永远不画到框外。

### 2.4 点阵是核心元素：两种用法（画板 Dots、Rhythm）

用户原话："点阵其实有两种用法，一种是用来显示信息，还有一种是用动效，动画，ux/ui 行为来 pad 整个工作行为，让工作行为中带有律动，不至于间断……就像一首乐曲，也总有结束的时候，那我们就需要一些程序生成的旋律，来做软过渡。"

**信息点阵**
- 特点：静止、精确、可读。
- 统一模型 `DotField`：一个"列 × 行"的亮度场（0..1），由一个画师按点心距和点径画出。
  - 点心距：5、7、9 或 11 px；
  - 点径：2、3、4、5 或 7 px，永远是圆。
- 亮度档：ON 1.0 / DIM 0.45 / OFF 0.14；红点是唯一的强调。
- 原语：MARK（文字）、GLYPH（状态行）、BAR、WAVE、ORBIT、TRACK（时间轴）、PLOT、MATRIX、DIAL（极坐标弧）、PAGER。
- 规则：
  - 点阵只用于数据和状态，不作装饰底纹（背景网格除外）；
  - 同一屏点径不超过三种；
  - 所有动画共用一个时钟。

**律动点阵**
- 特点：流动、程序生成、可打断，用来填工作流里的间断。
- 节拍：96 BPM，一拍 625 ms。
  - 直接操作的回应不超过 1 拍；
  - 场景切换不超过 2 拍；
  - 连续发生的过渡对齐到拍上。

六个动机：

| 动机 | 长度 | 何时 | 形态 |
|---|---|---|---|
| ARRIVE | 2 拍 | 新状态出现（打开、展开、算完） | 点从中心向外按种子延迟亮起 |
| LEAVE | 1 拍 | 旧状态离开（换文件、关闭、取消） | 逐点随机熄灭 |
| BREATH | 4 拍循环 | 等待（转换、分层、网格） | 一道慢波横扫；有进度时波前就是进度 |
| CADENCE | 3 拍 | 完成（保存、提交、导出） | 从触发点向外一圈涟漪，然后安静下来 |
| NOTICE | 2 拍 | @我、冲突、出错 | 一个红点放大一次再回落 |
| DRIFT | 8 拍，环境 | 30 秒没有输入 | 背景点阵以 5–20% 的幅度漂移，任何输入立刻停 |

工作流中的间断与对应动机：

| 间断 | 动机 | 做法 |
|---|---|---|
| 启动 → 第一帧 | BREATH → ARRIVE | 影像由点阵逐块显影 |
| 换文件 | LEAVE → ARRIVE | 显影顺序由文件哈希决定，每个文件有自己的旋律 |
| 等计算 | BREATH | 标题条底边一行慢波，完成时以 ARRIVE 收尾 |
| 保存 | CADENCE | 从保存按钮沿顶栏一圈涟漪 |
| 撤销 / 重做 | LEAVE / ARRIVE | 被改区域边缘闪一行点 |
| 面板展开 / 收起 | ARRIVE / LEAVE | 一拍之内完成 |
| @我 / 冲突 | NOTICE | Glyph 第三行红点脉动 |
| 无输入 30 秒 | DRIFT | 背景缓慢漂移，字标偶尔自行重排 |

**律动的五条规则**
1. 一个节拍。
2. 永不阻挡：任何输入都让动画立刻跳到终点状态，工作不等动画。
3. 由种子生成，不重复：同样的事每次略有不同，但同一个文件总是同一段旋律。
4. 影像数据上面不放动画。
5. 系统设置"减少动态效果"时，律动直接显示终点状态；信息点阵照常显示。

**架构草图**

```rust
let beat = Conductor::new(96.0);
let m = Motif::Arrive.seeded(file_hash);
let field = m.at(&from, &to, beat.phase(t)); // 纯函数，可逐拍测试
// 外壳：任何输入 → m.finish()
```

---

## 3. 原型（设计画布）

画布链接见 §0；仓库副本在 `docs/design/prototype/<Board>.dc.html`，布局在 `canvas.json`。

| 画板 | 内容 | 状态 |
|---|---|---|
| Main · 工作区 | v2 Nothing 风格整体布局 | 已实现，将被 Calm 取代 |
| Ring · 快捷环 | 圆形菜单、点阵弧、扇形选中 | 已实现 |
| Notes · 记录板 | 协作记录、@我提示卡 | 已实现 |
| System · 设计规范 | 色板、字体、组件 | 已实现 |
| Files / FileStates | BIDS 与文件夹导航器、打开中、未保存确认、问题就地显示 | 已实现 |
| Inspector · 编辑项收纳 | 区块折叠、工具 × 选项表、⌘K | 已实现，将改成分页 |
| Zoom · 放大 | 倍率控件、小地图、体素网格 | 已实现，控件将移到悬停层 |
| Window · 窗口 | 原生窗口只换颜色 | 已实现 |
| Start · 无文件时 | 大字标、最近打开、拖放 | 已实现 |
| FourD · 4D 采样 | 时间轴、时间曲线、层剖面 | 已实现，将精简 |
| Motion · 进度与动效 | 点阵进度、悬停动效 | 已实现 |
| Audit · 现状审视 | 83 个元素的问题清单（9 处） | 分析 |
| Hierarchy · 信息分级 | T0–T3 四层与三条规则 | **已批准，待实现** |
| Dots · 点阵组件 | DotField 模型与 10 个原语 | **已批准，待实现** |
| Calm · 静止时的工作区 | 新的工作区：顶栏只有字标、文件名、Glyph、保存；工具栏只有图标；检查器 = 笔卡 + 页签点阵；无状态栏；任务浮条 | **已批准，待实现** |
| States · 悬停与状态 | 标题条（静止、悬停、放大、斜切、计算中、窄）、顶栏状态、4D 时间轴静止与悬停 | **已批准，待实现** |
| Rhythm · 律动 | §2.4 的律动系统 | **已批准，待实现** |

用户在 Rhythm 画板之后回复"可以"，以下四项随之确认：
- 去掉状态栏；
- 撤销/重做移出顶栏（⌘Z、快捷环、⌘K）；
- 导航器默认关闭；
- SEGMENT/SAMPLE 切换从顶栏移到时间轴（关掉时间轴即回到分割）。

---

## 4. 实现进度（全部已推送到 main）

**测试状态**：工作区共 251 个测试，GUI 测试 10 个，全部通过；clippy 无警告。

### 4.1 Crates

| Crate | 内容 |
|---|---|
| `vb-core` | 体积、仿射、流式 NIfTI-1/2 读写（含 4D：`write_series`、`write_frames`、`SliceReader::next_frame`）、32³ brick 网格 |
| `vb-seg` | 稀疏 brick 标签体积；`StrokeOp` 与逐体素后写者胜；冲突检测；个人撤销/重做（`restored` 链记录每个恢复体素的直接前任）；多种笔刷、推拉、填充 |
| `vb-render` | 无窗口 wgpu 切片渲染（GPU brick 池、页表、多分辨率回退、LRU）；CPU 参考实现与视觉回归（`tests/visual.rs` + goldens）；体素网格 |
| `vb-store` | Zarr v3 多尺度 brick 缓存 |
| `vb-sync` | 离线优先协作：服务器序号（权威版本）、断线重连补发、按内容分房间、日志持久化 |
| `vb-layers` | 等距与等体积（Waehnert）皮层分层；增量重算；并行分块计算 `compute_all_with`（受 `VOXELBASE_THREADS` 控制） |
| `vb-mesh` | 增量 Surface Nets 与 CPU z-buffer 渲染、拾取；连续相机基 |
| `vb-app` | 无界面的 `Viewer` + GPUI 外壳 `voxelbase` |

### 4.2 `vb-app` 库模块（无界面、可测试）

| 模块 | 内容 |
|---|---|
| `viewer` | 导航、工具、笔画、撤销、保存、缩放档位 `ZOOM_STEPS`、`zoom_at`、小地图、后台分层任务 |
| `layout` | 布局网格：边距 8，`DRAWER_W = 300`，导航器抽屉与时间轴区域，macOS 标题栏留 28px |
| `testkit` | 无界面行为测试：不变量检查，按种子生成随机场景，失败时自动缩成最短复现 |
| `files` / `open` / `recent` | BIDS 与文件夹工作区、分割配对与特异度打分、保存路径；后台打开（`first_fitting` 跳过网格不一致的分割）；最近打开列表 |
| `commands` | ⌘K 的 42 个命令 |
| `series` | 4D 帧缓存、均值、tSNR、DVARS 与稳健尖峰检测、层剖面、TSV 导出 |
| `wordmark` | 程序生成的 5×7 点阵字标，悬停时乱码 → 生命游戏 → 归位 |
| `dots` | **点阵统一模型** `DotField`：列 × 行的 `Ink`（Clear / Paper / Faint / Live / Data / Tint），可带 ring（外圈）和 knob（大点）；构造函数 `text`（5×7 字库 A–Z、0–9）、`bar`、`scale`、`row`、`rows`、`cells`、`levels`、`plot`、`wave`；`morph` 溶解；`rand` / `seed_of` 是所有生成动效唯一的随机源 |
| `rhythm` | **律动**：`TEMPO`（96 BPM 的 `Conductor`）、六个 `Motif`、纯函数 `Phrase::at(from, to, phase, reduced)`、`finish`、`live_scale`；已测试，尚未接入界面 |
| `backdrop` | 快捷环下的背景模糊 |
| 其他 | `labels`、`notes`、`conflicts`、`qc`、`quick`、`oblique`、`surface`、`tools`、`edit`、`session` |

### 4.3 GPUI 外壳（`crates/vb-app/src/bin/`）

| 文件 | 行数 | 内容 |
|---|---|---|
| `voxelbase.rs` | 约 4600 | 主外壳：状态、键盘、布局、顶栏、工具栏、视图、检查器、状态栏 |
| `voxelbase/ui.rs` | 约 700 | 设计变量与组件（`glass`、`mono`、`dots` 数字、`dot`、`dot_grid`、`Tip`）；**唯一的点阵画师** `ui::field(DotField)`（`.dot` `.gap` `.pitch` `.knob` `.arc` `.size` `.animate`）、`ui::ink`、共享时钟 `ui::clock()`；`dot_bar`、`march`、`glyph` 是它的薄封装 |
| `voxelbase/nav.rs` | — | 导航器、打开流程、未保存确认卡 |
| `voxelbase/start.rs` | — | 启动界面、最近打开、拖放、加载面板 |
| `voxelbase/palette.rs` | — | ⌘K、工具 × 选项表、钉住（`pins.txt`） |
| `voxelbase/chrome.rs` | — | 原生窗口配色：Windows DWM；X11 `_GTK_THEME_VARIANT`（用 x11rb 按 PID 找窗口）；macOS 透明标题栏 |
| `voxelbase/fourd.rs` | — | 4D 时间轴、时间曲线卡、层剖面卡、导出 |

### 4.4 性能（真实数据 240×320×320，4 核）

- 厚度场：2.53 s → 0.89 s；
- 等体积分层：4.14 s → 1.77 s；
- 启动与内存的数据见 `DESIGN.md` §14.1。

### 4.5 已向用户汇报过的流程改动

- 带参数启动时窗口先出现，图像在后台打开。
- 上一个/下一个图像用 ⌘↑↓：设计稿里的 ⌥↑↓ 已被斜切占用。
- 默认分割按特异度选择，并跳过网格不一致的候选。
- 用 `-l` 指定但没有配对上的分割，也会列在分割选项里。
- 修复的崩溃：GPU 图像延迟约 1 秒释放；0×0 窗口；X11 的 raw-window-handle。

---

## 5. 技术约束与坑（GPUI 0.2.2）

- **没有的能力：** 自定义 shader、背景滤镜、字距 API。
  - 磨砂由我们自己做；
  - 字距靠逐字排版模拟。
- **可用的能力：** `request_animation_frame`、`with_animation`、`group_hover`、`.tooltip(AnyView)`、`ExternalPaths` 拖放。
- **X11：** `HasWindowHandle` 会 `unimplemented!()` panic。
  - 改用自己的 x11rb 连接，按 `_NET_WM_PID` 找到窗口；
  - 设属性后要 `.check()`，否则连接关闭前服务器还没处理。
- **GPU 图像释放：** 不再显示的 `RenderImage` 必须延迟约 1 秒再 `drop_image`，否则会在 atlas 上传时 panic。
- **4D 渲染：** 4D 文件用 CPU 渲染器，因为帧不停切换，不必每帧重建 GPU 缓存。
- **Windows 交叉检查：** 完整检查会被 `ring` 需要 MinGW C 编译器挡住。DWM 相关代码在独立 crate 里单独检查过。
- **磁盘：** 容器磁盘有限，`target/` 很大。空间不够时先删 `target/debug`。

---

## 6. 开发与测试命令

```sh
cargo test --workspace                          # 全部测试
cargo test -p vb-app --test headless            # 无界面行为测试；VB_SCENARIOS=400 跑更多种子
VB_GUI_TEST=1 cargo test -p vb-app --test gui     # GUI 端到端（需要 Xvfb、xdotool、ImageMagick）
cargo clippy --workspace --all-targets
cargo run --release -p vb-app -- <image|folder> [--labels rim.nii.gz]
cargo run --release -p vb-app -- --phantom      # 体模
cargo run --release -p vb-app -- --screenshot out.png --size 1440x900
```

**真实数据**
- 运行 `tools/real-data/fetch_ds001168.sh`，数据下载到 `target/real-bids`（OpenNeuro ds001168），约 1 GB。
- 内容：
  - sub-01..03 解剖像；
  - sub-01 前额叶 BOLD：200×60×40，150 帧，TR 4 s。
- 脚本还会生成两个自动 rim（很粗糙），放在 `derivatives/autorim`：
  - 解剖 rim：由 `examples/startup.rs` 生成；
  - EPI rim：由 `epi_rim.py` 生成，需要 numpy 和 scipy。

**设计画布的发布**：用 Artifact 工具更新上面的链接。
- 先 read 最新的 `project/canvas.json`；
- 新画板加进 `boards` 和 `order`；
- 发布时 `root` 设为本地画布目录，`files` 里列出新的 `project/<Board>.dc.html`；
- 发布后把副本同步回 `docs/design/prototype/`。

---

## 7. 接下来要做的

### 7.1 第一步：DotField 重构 —— **已完成**

- `vb_app::dots` + `vb_app::rhythm`（见 §4.2），外壳只剩一个画师 `ui::field`
- 已迁移：进度条、march、Glyph、字标、快捷环刻度弧（`.arc`）、视图倍率刻度、4D 时间轴（ring = 当前帧）、导航器头部进度格与每个受试者行、启动页最近打开的进度格与打开进度
- 有意未迁移：4D 时间曲线卡里的连续 y 曲线（量化成 `DotField::plot` 会改变外观，留给 7.2 的 4D 精简一起做）、背景 24px 点阵网格（装饰底纹，不是点阵组件）、单个状态点 `ui::dot`
- 验证：体模、BIDS、4D 三个状态整窗截图与重构前逐像素相同（`compare -fuzz 2%` 差 0 像素）

### 7.2 第二步：静止的分级界面（Calm + States 画板）

**顶栏**
- 只留：字标、文件名最后一段（悬停显示完整路径和几何）、Glyph、保存。
- 去掉：面包屑、几何、4D 标签、模式切换、协作四件套、SAVED 文字、撤销/重做。
- 未保存时，保存按钮角上一个墨黑点。
- 悬停 Glyph 时浮出一句话；离线时 Glyph 整体变暗。

**工具栏**
- 只留图标：去掉分组字（FILES / VIEW / EDIT）和角上的键位字母，名称与快捷键在悬停提示里。
- 底部是快捷环按钮。

**视图标题条**
- 静止时只有圆点和视图名。
- 离开默认值时常驻一个点阵数字（如 `4×`、`12°`）。
- 位置、刻度、FIT 只在悬停时出现。
- 计算中时，标题条底边一行点阵波动，不写字。
- 宽度不够时按 位置 → 刻度 → FIT 的顺序隐藏。**这样修掉了现在标题条画到框外的 bug。**

**检查器**
- 上方是笔卡：标签色块、名称、Doto 尺寸数字、对数刻度点阵。
- 下方是页签点阵：01 CURSOR、02 TOOL、03 LAYERS、05 QC、06 NOTES、04 COLLAB。一次一页，有事的页签亮红点。
- 说明文字不再常驻。

**状态栏和后台任务**
- 去掉状态栏：GPU 信息和快捷键进 ⌘K。
- 后台任务以底部居中的浮条出现，完成即消失。

**导航器**
- 默认关闭（` 打开）。

**4D 时间轴**
- 静止时只有播放、帧号、点阵。
- FRAME / MEAN / TSNR 收进帧号旁的菜单；图例和键位悬停时出现。
- SEGMENT / SAMPLE 切换放在时间轴上。

**更新测试**
- 更新 `layout` 测试和 GUI 测试；
- 加一个"静止时可读元素 ≤ 18"的检查（可以在外壳里数元素，或者对截图做断言）。

### 7.3 第三步：律动动机（Rhythm 画板）

按 §2.4 的间断表逐个接入，顺序是：
1. 换文件（LEAVE → ARRIVE，以文件哈希作种子）；
2. 等计算（BREATH）；
3. 保存（CADENCE）；
4. @我（NOTICE）；
5. 展开 / 收起；
6. DRIFT。

要求：
- 每个动机在 testkit 里逐拍断言；
- 保证任何输入都会 `finish()`；
- 尊重系统"减少动态效果"的设置。

### 7.4 之后（路线图，未设计）

- 协作 QC；
- instacorr；
- WASM 插件；
- AI 笔刷；
- 更好的自动 rim。

动手之前，都要先在画布上设计并取得同意。

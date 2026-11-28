# VoxelBase（Rust 版）设计文档

> 状态：草案 v0.1 · 分支 `claude/rust-fmri-viewer-8031gh`
> C 版实现保留在 `legacy/` 目录，作为移植参考。

## 1. 定位

**一个面向 7T laminar 研究的高分辨率解剖分割协作平台。**

- 主要数据：MP2RAGE（UNI / INV2），0.8mm 及更高分辨率（上采样、离体），单个 3D 体积可达数 GB
- 核心任务：GM/WM 边界的精细分割（LAYNII rim），多人分区协作修正
- 3D 用于 QC，不追求电影级渲染
- 平台：macOS、Linux

### 非目标（明确删掉的）

- 物理引擎
- 电影级渲染、路径追踪、光线追踪

## 2. 技术栈

| 层 | 选择 |
|---|---|
| UI | GPUI |
| GPU 渲染与计算 | wgpu（Metal / Vulkan），与 UI 解耦，离屏渲染后交给 GPUI 显示 |
| 存储 | Zarr v3 分块 + 多分辨率金字塔 + mmap；原始 NIfTI 只读 |
| 并行 | rayon |
| 网格 | Surface Nets（按 brick 增量） |
| 协作服务 | axum + WebSocket，SQLite 持久化 |
| 插件 | 内置：Rust crate + trait 注册；外部：WASM 组件（wasmtime + WIT） |
| 脚本 | VBL（从 C 版移植） |

## 3. Crate 划分

```
crates/
├── vb-core     体数据模型、affine、NIfTI IO、brick 网格、强度统计
├── vb-seg      brick 化 label volume、StrokeOp、LWW 合并、个人撤销、智能笔刷
├── vb-mesh     (计划) 增量 Surface Nets、厚度/曲率/拓扑检查
├── vb-store    Zarr v3 多分辨率 brick 缓存（已实现）
├── vb-render   wgpu 无头切片渲染 + CPU 参考实现 + 视觉回归；(计划) brick 缓存、网格显示
├── vb-sync     (计划) 协作协议与服务器
└── vb-app      Viewer 状态（布局/交互，无 UI 依赖）+ GPUI 外壳
```

原则：`vb-core`、`vb-seg`、`vb-mesh` 不依赖 GPU 和 UI，可以在无头环境里测试，也可以被 CLI、服务器、插件复用。

## 4. 统一的 brick 系统

所有大体积数据都按 **32³ brick** 分块。存储、显存缓存、分割编辑、网格增量更新、协作同步共用同一套 brick 坐标。

- `BrickCoord(bx, by, bz)` = 体素坐标 / 32
- 空 brick 不分配内存（label volume 是稀疏的）
- 每个 brick 有独立版本号，用于增量网格、显存上传、同步

## 5. 分割编辑模型

### 5.1 StrokeOp

所有修改（手动画笔、智能笔刷、AI、撤销）都表示为一个操作：

```
StrokeOp {
  id: OpId { author, lamport },   // 全局唯一，且全序
  label: u16 (0 = 擦除),
  voxels: 按 brick 分组的体素集合,
}
```

- **在发送方光栅化**：智能笔刷的结果先在本地算成体素集合，再同步。避免各端浮点差异导致结果不一致。
- 同步时按 brick 分组并做 RLE 压缩（计划）。

### 5.2 合并：逐体素 Last-Writer-Wins

每个体素记录最后写入它的 `OpId`。应用一个操作时，只有当 `op.id > 体素当前的 OpId` 才覆盖。`OpId` 按 `(lamport, author)` 全序比较，所以**无论操作以什么顺序到达，所有副本最终一致**（交换律 + 幂等）。

### 5.3 个人撤销

撤销只针对**自己**的操作。实现：生成一个新的 `StrokeOp`，把该操作写过、且**至今仍归属于该操作**的体素恢复为写入前的值。已被别人后来覆盖的体素不动。

撤销本身也是普通操作，同样经过 LWW 合并与同步。

### 5.4 标签保护

笔刷可以带 `protect: Set<label>`，被保护的体素不会被覆盖。rim 模式预设：涂 GM 时保护 WM，反之亦然。

## 6. 智能笔刷

- 尺寸单位为 **mm**（通过体素尺寸换算），跨分辨率手感一致
- 拖动时预览，松开时提交为一个 `StrokeOp`

| 优先级 | 笔刷 | 说明 |
|---|---|---|
| 1 | 自适应强度 | 采样中心邻域的 均值±k·σ，只涂落在范围内的体素，且必须与中心连通 |
| 2 | 测地线（边界停止） | 笔刷球内以梯度加权的 fast marching，遇强边界停止 |
| 3 | 边界推拉 | 沿 GM/WM 边界局部膨胀/腐蚀 1–n 个体素 |
| 4 | 标签保护 | 见 5.4 |
| 5 | 3D 传播 | 逐层沿边界传播并重新吸附 |
| 6 | AI 交互分割 | 插件（ONNX，如 nnInteractive） |

### MP2RAGE 注意事项

- UNI 图像背景有"椒盐"噪声：强度统计只在脑内（或用 INV2 做背景掩膜）计算
- GM/WM 在 UNI 上呈明显双峰，自适应笔刷的默认 k 可以较小（初始值 1.5）

## 7. 3D QC：快速表面重建

- 以 label volume 的 WM（或 WM+GM）二值掩膜为输入，按 brick 运行 Surface Nets（带 1 体素重叠，无缝拼接）
- 修改后只重算脏 brick
- LOD：从金字塔粗级别提取远景网格
- 功能：2D/3D 双向联动、皮层厚度着色、曲率着色、欧拉数拓扑检查、3D 错误标记（同步给协作者）
- 渲染：Blinn-Phong / matcap + 轻量 AO

## 8. 大数据

- 首次打开时后台把 NIfTI 转成 Zarr 分块 + 金字塔缓存，之后秒开、随机读取
- 显存：固定大小的 brick 池 + 页表，只加载可见 brick 的所需级别
- 体素在显存里保持原类型（int16 / f16）

## 9. 协作

- 同步**状态与操作**，不同步原始影像
- 加入会话前比对底图内容哈希
- 多人光标、跟随模式、区域认领（软锁）、编辑归属热图
- 协作 QC：任务队列、双盲重复评分、κ 一致性、分歧仲裁、CSV / BIDS derivatives 导出

## 10. 界面测试策略：离屏渲染 + 视觉回归

所有像素都由 `vb-render` 离屏生成，GPUI 只负责显示图像和处理输入。

- **双重基准**：每个测试视图既与 CPU 参考实现（同一套数学）比对，捕捉着色器错误；又与 `tests/golden/*.png` 比对，捕捉意外改动
- **容差**：每通道 ≤2，且超差像素 ≤0.2%（不同 GPU 的 FMA 会让个别体素边界的最近邻采样翻转）
- **无显示器 CI**：Linux 上用 Mesa lavapipe（软件 Vulkan）运行
- 失败时把 actual / expected / diff 三张图写到 `target/visual-diff/`
- 有意修改后用 `UPDATE_GOLDEN=1` 重新生成
- **端到端 GUI 测试**（`VB_GUI_TEST=1`）：在 Xvfb 下启动真正的 GPUI 窗口，用 xdotool 发送点击、滚轮、按键，每步截取窗口，要求三个切片区域与 `Viewer` 离线渲染逐像素一致（同样的容差），信息面板必须有文字
- 交互逻辑全部在 `vb_app::Viewer` 里（输入为设备像素），GPUI 只做显示和事件转发，所以逻辑可以单元测试
- 已知：Xvfb 下（无窗口管理器）GPUI 的第一帧要等到第一个输入事件才呈现，测试启动后先把鼠标移到信息面板上

## 11. 界面编辑模型（已实现）

- 工具：navigate、brush、adaptive、geodesic、grow border、shrink border
- 一笔 = 一个 `StrokeOp`：按下到松开期间的写入先放在 `pending`，显示时叠加在已提交标签上（`Overlay`），松开时提交为一个操作（一次撤销、一条协作消息，放入 `outbox`）
- 拖动时按半径的一半插值落点，快速拖动不留空隙
- 2D 模式："在切面上"的定义与渲染器一致（体素中心投影到切面后最近邻取回自身），即屏幕上看到哪层就涂哪层，斜网格也成立
- 边界推拉在一笔内基于已提交标签计算，来回扫同一处只移动一个体素
- "保留其他标签"：涂色只填背景，擦除只擦当前标签
- GPU 标签按 32³ brick、u16 打包存储，编辑只上传脏 brick（64KB/brick）
- UI 只是原型：外观和布局以后会换成更现代的组件与样式，行为全部在 `vb_app::Viewer`，GPUI 层只做显示和事件转发

## 12. 大数据：缓存与流式渲染（已实现）

- **转换**：NIfTI 按 32 层一个 slab 流式写入 Zarr v3（chunk = 32³ brick，zstd，全零 chunk 不写），再逐层 2×2×2 均值生成金字塔直到单个 brick。440×440×352（272MB）：0.8 秒，峰值内存 62MB。写入 `.partial` 目录，完成后改名，崩溃不会留下"看似完整"的缓存
- **兼容**：OME-NGFF `multiscales` 属性，Python `zarr.open_group` 可直接读取（已验证数值一致）
- **缓存键**：源文件路径 + 大小 + 修改时间；第二次打开 0.2 秒
- **`BrickSource`**：磁盘 store 与内存金字塔（`MemoryPyramid`）同一接口，应用只有一条渲染路径
- **GPU**：固定大小 brick 池 + 每层页表；按缩放选层（体素不小于像素的最粗层）；缺 brick 时着色器退到已驻留的更粗层，最粗层常驻；LRU 淘汰，当前帧需要的不淘汰；后台线程读取，每次请求替换队列（滚走的视图不再排队）
- **标签**：稀疏标签池 + 页表，无标签的 brick 不占显存，池按需翻倍扩容；编辑只上传脏 brick
- **测试**：GPU 与按层采样的 CPU 参考逐像素一致（各层、粗层回退、小池反复淘汰、磁盘读取、标签池扩容与释放）
- **局限**：编辑用的 `LabelVolume` 仍在内存中（稀疏，只有有标签的 brick 占内存）；保存时仍生成稠密 NIfTI

## 13. 路线图

| 阶段 | 内容 | 状态 |
|---|---|---|
| 0 | 离屏渲染 + 视觉回归；GPUI 外壳 + 端到端 GUI 测试；Zarr + brick 流式加载 | **已完成** |
| 1 | 核心 viewer：三视图、斜切片、窗宽窗位、colormap、overlay；场景文档 | 待做 |
| 2 | 分割：brick label volume、StrokeOp、撤销、智能笔刷、rim 模式 | **已接入界面**：笔画实时预览、2D/3D、保留其他标签、撤销重做、保存；GPU 按 brick 增量上传 |
| 3 | 3D QC：增量 Surface Nets、联动、厚度/拓扑 | 待做 |
| 4 | 协作：同步服务器、多人光标、协作 QC | 待做 |
| 5 | 实时分层预览、4D/instacorr、WASM 插件、AI 笔刷 | 待做 |

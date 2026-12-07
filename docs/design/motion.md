# 动画标准与自动测试（方案已确认，实施中）

> 2026-11-30 起草。用户原话："我们需要一套可靠的动画标准，和动画自动测试框架，现在的测试非常的原始，通过 llm 快速截图，非常的不可靠。"
> 用户 2026-11-30 确认方案并给出 §4 的三项决定；规则最终并入 `language.md` §5，实现细节并入 `DESIGN.md`。

## 0. 现状与问题

- 曲线（`vb_app::ease`）和节拍、动机（`vb_app::rhythm`）是纯函数，有单元测试。
- 外壳里约 40 处 `Instant::now()` / `SystemTime::now()`，另有约 30 处 `.elapsed()` 隐式读墙上时间（transition、compact、start_motion、nav、workspace_menu、主文件……）。只有 `transition.rs` 认 `VOXELBASE_FREEZE_TRANSITION`，其余动画无法定格、无法逐帧推进。
- UI lint 只在 0.1 / 0.2 / 0.3 / 0.45 s 四个定格点做**静态**检查。没有任何测试回答这些问题：动画连续吗？时长对吗？用的是哪条曲线？中途反向会跳吗？输入能立刻打断吗？终点和静止画面一致吗？
- 剩下的靠 agent 截几张图再“看看像不像”：时刻不确定、结论不可复现、漏掉帧间问题。

**根本原因：动画依赖墙上时钟，而且动画的“规格”只写在注释和文档里，不在代码里。** 所以方案分两半：先把标准写成数据，再让时间可控。

---

## 1. 动画标准

### 1.1 每个动画都要有一张“规格卡”

界面里的每一个动画登记在一个目录里（`vb_app::motion::CATALOG`），文档里的表由它生成，代码和文档不会分叉：

| 字段 | 含义 | 例 |
|---|---|---|
| `id` | 稳定的名字 | `tab.slide`、`files.open`、`fold.compact` |
| `role` | ENTER / EXIT / MOVE / RESPOND / PHRASE / AMBIENT | MOVE |
| `curve` | SETTLE / LEAVE / GLIDE / LINEAR（只限折叠类）/ 动机 | GLIDE |
| `beats` | 时长，以拍计（宜取 1/16 拍的整数倍） | 3/8 |
| `stagger` | 依次出现时的间隔（默认 1/16 拍） | — |
| `props` | 动的是哪些量，及起止值 | `opacity 0→1`、`dy 6→0 px` |
| `interrupt` | FINISH（输入跳到终点）/ REVERSE（反向原路返回）/ IGNORE（只限环境动效） | REVERSE |
| `reduced` | 减少动态时的行为：END（直接终点）/ OFF（不出现） | END |
| `trigger` | 由什么触发（人读的说明） | 点页签 |

### 1.2 规则（每条都对应一个自动断言）

| # | 规则 | 断言方式 |
|---|---|---|
| M1 | **一个时钟。** 外壳不准直接读墙上时间。 | 源码静态检查：`Instant::now` / `SystemTime::now` 只能出现在 `motion::clock`。 |
| M2 | **时长按拍登记，实测与登记一致。** 不设统一上限（用户 2026-11-30）；时长以拍为单位写在规格卡里。 | 轨迹里实测：从第一帧变化到最后一帧变化的时间 = 规格时长 ± 1 帧。 |
| M3 | **曲线合用途。** ENTER 用 SETTLE，EXIT 用 LEAVE，MOVE 用 GLIDE。 | 目录检查 + 轨迹拟合：实测进度曲线与规格曲线的最大偏差 < 2%。 |
| M4 | **端点精确。** 第 0 帧 = 起始状态，最后一帧 = 终点状态；终点画面与“关闭动效”时的静止画面逐像素相同。 | 轨迹端点比较；终帧截图与 reduced 截图比较（零容差）。 |
| M5 | **连续、不跳。** 相邻两帧每个属性的变化不超过 规格曲线最大斜率 × 帧长 × 1.5；不能出现一帧闪现再消失。 | 轨迹逐帧检查（60 fps 与 30 fps 两种步长各跑一遍）。 |
| M6 | **可打断。** FINISH 类在输入后的下一帧到终点；REVERSE 类从当前值原路返回，不跳变。 | 在 25% / 50% / 75% 处注入输入或反向，检查下一帧。 |
| M7 | **影像不动。** 影像区域任何一帧要么不画，要么逐像素等于静止渲染。 | 每帧影像区域与参考渲染比较（零容差）。 |
| M8 | **中间帧也守规矩。** 过渡中的帧都要通过 UI lint（不截断、不重叠、浮层不盖影像）。 | 每 1/16 拍取一帧跑现有 `lint()`。 |
| M9 | **会停。** 非环境动画结束后，界面不再请求重画；环境动画（DRIFT、等待动态）遇输入在 0.15 s 内退场。 | 计数结束后的 `request_animation_frame`。 |
| M10 | **由种子决定。** 同一种子、同一时间序列 → 同一组帧。 | 跑两遍，轨迹逐字相同。 |
| M11 | **减少动态。** reduced 时 END 类零中间帧，OFF 类不出现。 | 轨迹里中间帧数为 0。 |
| M12 | **预算。** 动画中每帧绘制的方块数不超过上限（避免 scene too large），单帧外壳耗时不超过 8 ms。 | 探针记录方块数与耗时。 |

---

## 2. 测试框架：时间可控 + 数值轨迹，而不是截图

### 2.1 第一层：可控时钟（基础设施）

- 新模块 `motion::clock`：全进程唯一的时间来源。三种模式：
  - `Real`（默认）；
  - `Frozen(t)`（取代 `VOXELBASE_FREEZE_TRANSITION`，对所有动画生效，不只 transition）；
  - `Manual`：`VOXELBASE_CLOCK=manual`，时间只在测试发出 `step <ms>` 时前进。测试通过一个控制管道（环境变量给出的 FIFO / 文件）发送 `step 16.667`、`key …`、`click …`，然后等外壳回报“这一帧画完了”。
- 75 处直接读时间的地方全部改成 `clock::now()`，M1 的静态检查保证以后不会回来。

### 2.2 第二层：纯函数测试（无窗口，`cargo test` 里每次都跑）

动画的样子尽量写成库里的纯函数 `fn look(id, p) -> Look`（像现在的 `Stage::folding`）。目录里每个条目自动生成测试：

- 在 0..1 上取 240 个点：端点（M4）、单调性、最大斜率（M5）、与规格曲线的偏差（M3）；
- 模拟反向：任意时刻改目标，值不跳（M6）；
- reduced 时只有终点（M11）；
- 目录本身：时长、曲线和角色相符（M2、M3）。

这一层快（毫秒级）、在 macOS 上直接跑，覆盖大部分规则。

### 2.3 第三层：轨迹测试（真窗口 + 手动时钟）

- 探针（`VOXELBASE_PROBE`）多记两样东西：每个元素当前的动画属性（`anim=tab.slide p=0.42 o=0.8 dx=… dy=…`），以及本帧方块数和耗时。
- 测试用手动时钟逐帧推进，得到一份**轨迹**：`帧 × 元素 × 属性` 的数值表。所有判断都在这张表上做（M2–M12），不靠看图。
- 失败时输出：出问题的那一帧编号、元素、属性的期望与实际值，外加该帧前后各两帧的截图，方便人看——截图只用来解释失败，不用来判定。
- **轨迹快照**：每个场景的轨迹压缩成文本（每 1/16 拍一行），存在 `crates/vb-app/tests/motion/*.trace`。改动画时 diff 一目了然；有意修改用 `UPDATE_GOLDEN=1` 重新生成。

场景（中英文各一遍）：进入工作区、返回起始页、切换页签、文件侧栏开合、工作区 ⇄ 小窗口折叠（含中途反向三次）、起始页随尺寸渐隐、检查器页展开、⌘K、保存的 CADENCE、等待 BREATH。

实际覆盖（2026-12-01 核对 `CATALOG` 的 24 张卡）：每张卡都有轨迹检查。新加的三张：`crumb.leave`（⌘↓ 换到下一个文件，并检查 ARRIVE 在它结束后一个十六分拍内接上）、`revert.flash`（第一个视图上点一笔再 ⌘Z）、`wordmark.idle`（漂移开始 4 拍后）。`motif.notice` 在单独的 `ui_lint::a_note_for_me_plays_notice` 里：测试在进程内起一个 `vb-sync` 服务器，应用 `--join` 进房间，另一个客户端写一条给我的便签。⌘K 打开没有动画。

### 2.4 第四层：给人看的胶片（不参与判定）

`cargo run -p vb-app --bin motion-sheet -- <场景>` 用手动时钟导出一张“胶片”：每 1/16 拍一格，下面画各属性随时间的曲线和规格曲线的叠图。用于设计评审、发到画布，替代“让 LLM 截几张图看看”。

### 2.5 平台

- 第一、二层在 macOS / Linux 都跑，进 `cargo test --workspace`。
- 第三层用真窗口经 `voxelbase ctl` 驱动（`VB_GUI_TEST=1`，见 DESIGN §14.8）。手动时钟让它不再依赖机器快慢，结果可复现。macOS 上可以用同一套轨迹以窗口模式跑（不截图的规则都能检查）。

---

## 3. 分步实施

1. **时钟**（已完成）：外壳 `clock.rs` + 改掉所有直接计时 + M1 静态检查。行为不变（现有测试全过、截图逐像素相同）。
2. **目录与纯函数测试**（已完成，结果见 §5、§6）：把现有动画（三条曲线的过渡、页签、文件侧栏、折叠、起始页渐隐、字标、六个动机）登记进 `CATALOG`，补 `look()` 纯函数，第二层测试上线。会发现一批现在不合规的地方，逐条列给用户，由用户决定改动画还是改规则。
3. **轨迹探针与第三层**（已完成，2026-12-01）：`VOXELBASE_CLOCK_STEP` 驱动管道、探针里的动画值、轨迹快照 `crates/vb-app/tests/motion/*.trace`、`ui_lint::motion_traces`。已做全部场景：进入工作区、返回起始页、文件侧栏开 / 合、检查器页展开、切页签、折叠、展开、折叠中途反向、保存的 CADENCE、等待的 BREATH（周期）、空闲 DRIFT（30 秒后开始）、起始页随尺寸渐隐（单调、无时间）。⌘K 打开没有动画，无可追踪。 2026-12-01 补上：起始页波纹 `start.waves` 与字标悬停 `wordmark.hover`（循环：两次回绕的间隔等于卡片）、新影像的 ARRIVE、笔刷刻度点 `dots.hover`、菜单点 `menu.dots`、储备区 `fill.touch`、新文件行 `row.arrive`（文件夹监视用真实时间，外壳时钟这时不动）、小窗口等待 `compact.wait`（渐入 0.96 拍、两拍一圈、输入后 0.15 s 让开）。查出两条，见 §5 第 8、9 条。每 1/64 拍一帧：M5 的阈值取标准曲线最陡的 1/64 拍再加四分之一；M2 允许最后一段 SETTLE“看起来已停”的尾巴。顺带修了两处 M1：检查器页的上升改用外壳时钟（原来是 GPUI 自己的实时动画）；返回起始页的交接改在渲染时按外壳时钟判断（原来是实时定时器，会和动画错开）。`transitions_hold_their_shape` 仍单独存在。
4. **胶片工具**（已完成，2026-12-01）：`cargo run -p vb-app --bin motion-sheet -- <场景>`。`DESIGN.md` §14.15 已更新；`language.md` §5、§10 未改。

## 4. 用户的决定（2026-11-30）

1. 时长不设统一上限（不限制在 1 拍内）；M2 只要求登记且实测一致。
2. “匀速进度 + 每个元素套分段曲线”（现在的折叠写法）是可反向动画的标准形式。
3. 中间帧 lint（M8）每 1/16 拍检查一次。

## 5. 第 2 步查出的不合规（2026-11-30，等用户决定）

目录（`vb_app::motion::CATALOG`）按代码现状如实登记，所以下面这些不是测试失败，而是登记在测试的“已知清单”里：改好一条就要从清单里划掉，出现新的就会失败。

**画面跳变（M5，纯函数测试实测，`transition.rs` 的 `KNOWN_JUMPS`）**

1. ~~**进入工作区时，Recent 列表和起始页底栏被“剪掉”。**~~ **已修（2026-11-30）**：它们比左栏晚半个 1/16 拍才开始离场，切换那一刻还有约 58% 不透明度。现在三块同时离场，总长不变；Transitions 画板里底栏第二块也有同样的延迟，一起改了。
2. ~~**视图边框进来时是“一下出现”，离开时却是淡出。**~~ **已修（2026-11-30）**：边框和标题栏同时以 SETTLE 淡入，与离开对称；图像仍直接出现。

**输入时的行为（M6：输入应该让动画跳到终点或原路返回）**

3. **场景切换不理会输入**（`scene.enter`、`mark.glide`、`compact.arrive` 会播完）；**返回起始页时前 234 ms 不接受输入**（`scene.leave`）。
4. **页签滑块中途再点别的页签，会先跳到上一个目标再滑**（`tab.glide`）；**新页内容上升动画**（`page.rise`）不被输入打断。
5. **悬停反馈换目标时重新开始**（`dots.hover`、`menu.dots`）；`fill.touch` 播完为止。这类反馈本身很短（120–420 ms），可以考虑把规则改成“反馈类允许重新开始”。

**曲线（M3：反馈类用了自己的曲线）**

6. `dots.hover` 用 1−(1−p)³，`menu.dots` 每个点线性推进、相隔 60 ms，`wordmark.hover` 和 `fill.touch` 是程序生成的。建议：`dots.hover` 换成 SETTLE（形状接近），`menu.dots` 的间隔换成 STAGGER（39 ms）；程序生成的两个保持 CUSTOM。

**时长不是 1/16 拍的整数倍（建议性）**

7. `fold.compact` 0.3 s（≈ 0.48 拍，最接近 ½ 拍 = 312 ms）；`compact.arrive` 0.75 s（1.2 拍，最接近 1¼ 拍 = 781 ms）；`dots.hover` 120 ms（最接近 ⅛ 拍 = 78 ms 或 3/16 拍 = 117 ms）；`menu.dots` 420 ms（最接近 11/16 拍 = 430 ms）；`wordmark.hover` 一圈 2.8 s（4.48 拍）。

**第 3 步轨迹查出的（2026-12-01，等用户决定）**

8. ~~**起始页波纹一圈是 3.88 拍，卡片 `start.waves` 写 4 拍。**~~ **已修（2026-12-01，用户选“改成正好 4 拍”）**：间隔从 2.25 改为 4 × 0.58 = 2.32 个波动单位，一圈正好 4 拍、与节拍对齐，波纹慢 3%。
9. ~~**小窗口的等待动态是“一下亮起”。**~~ **已修（2026-12-01）**：安静期过后的第一帧把整段安静时间当成渐入时间，强度从 0 直接跳到 1；现在只从满 1.2 s 那一刻开始算 0.6 s 渐入（轨迹查出）。

**另外**

- 起始页随窗口尺寸渐隐由窗口大小决定，不是时间上的动画，不登记。
- rhythm 的 LEAVE 动机在外壳里没有用到（文件侧栏收起用的是 LEAVE 曲线），不登记。

## 6. 目录（由 `tests/motion_catalog.rs` 生成，勿手改）

<!-- catalog: generated by tests/motion_catalog.rs -->
| id | role | shape | beats | ms | input | reduced | what moves | trigger |
|---|---|---|---|---|---|---|---|---|
| `scene.enter` | Scene | SEQUENCE | 0.9375 | 586 | Runs | End | start content o 1>0 + offset; chrome o 0>1 from its side; images cut in | open an image from the start screen |
| `scene.leave` | Scene | SEQUENCE | 1 | 625 | Blocks | End | chrome o 1>0 to its side; images cut out; start content o 0>1 | workspace menu: back to start |
| `mark.glide` | Move | GLIDE | 0.625 | 391 | Runs | End | wordmark place and size, start screen <> header | scene.enter / scene.leave |
| `tab.glide` | Move | GLIDE | 0.375 | 234 | Restart | End | page tab highlight x, old tab > new tab; both labels' colour | open another inspector page |
| `page.rise` | Enter | SETTLE | 0.5 | 312 | Runs | End | page content o 0>1, dy 6>0 px | open an inspector page |
| `row.arrive` | Enter | SETTLE | 0.5 | 312 | Finish | End | new navigator row o 0>1, dy 6>0 px; rows a quarter beat apart | a rescan finds new files |
| `files.open` | Enter | SETTLE | 1 | 625 | Reverse | End | files panel o 0>1, dy 6>0 px; group dots brighten and fall back | toggle the files panel |
| `files.close` | Exit | LEAVE | 0.25 | 156 | Reverse | End | files panel o 1>0, dy 0>6 px | toggle the files panel |
| `fold.compact` | Scene | FOLD · GLIDE | 0.48 | 300 | Reverse | End | workspace chrome o 1>0 to its side; images cut at 0.35; compact screen from 0.5 | window crosses the workspace's minimum size |
| `compact.arrive` | Scene | SEQUENCE | 1.2 | 750 | Runs | End | wordmark dots gather along seeded 3D paths (GLIDE), then settle (SETTLE) | workspace opens already too small |
| `compact.wait` | Ambient | CUSTOM: linear fade in 0.6 s after 1.2 s quiet; out 0.15 s | 2 (loop) | 1250 | GiveWay | Off | light running along the missing scale dots; a sweep across the wordmark | 1.2 s without input on the compact screen |
| `dots.hover` | Respond | CUSTOM: cubic ease-out 1-(1-p)^3 | 0.192 | 120 | Restart | End | hovered row of dots gain 0.45>1, spread | pointer over a row of dots |
| `menu.dots` | Respond | CUSTOM: linear per dot, 0.28 s each, 0.06 s apart | 0.672 | 420 | Restart | Off | workspace menu item dots' form | pointer over a workspace menu item |
| `wordmark.hover` | Respond | CUSTOM: scramble, Life, resolve; letters back in 0.35 s | 4.48 (loop) | 2800 | Reverse | Off | wordmark dots | pointer over the wordmark |
| `fill.touch` | Respond | CUSTOM: gaussian nudge decaying over its life | 1 | 625 | Runs | Off | reserve-area dots nudged up to 2.4 px and brightened near the pointer | pointer moves over the reserve area |
| `start.waves` | Ambient | CUSTOM: seeded ripples from the wordmark's last dots | 4 (loop) | 2500 | Runs | Off | start screen surface dots' brightness | start screen shown |
| `motif.arrive` | Phrase | MOTIF ARRIVE | 2 | 1250 | Finish | End | dots light from the centre by seeded delays; title strip run | a new image first on screen |
| `motif.cadence` | Phrase | MOTIF CADENCE | 3 | 1875 | Finish | End | one ripple outwards from the trigger, then quiet | save, commit, export |
| `motif.notice` | Phrase | MOTIF NOTICE | 2 | 1250 | Finish | End | one red dot grows once and falls back | @mention, conflict, error |
| `motif.breath` | Phrase | MOTIF BREATH | 2 (loop) | 1250 | Runs | End | a slow wave along a strip; the front is the progress when known | waiting for a computation |
| `motif.drift` | Ambient | MOTIF DRIFT | 8 (loop) | 5000 | GiveWay | Off | background dots drift by 5-20 % | 30 s without input |
| `crumb.leave` | Phrase | MOTIF LEAVE | 1 | 625 | Finish | End | old file name's letters in the header o 1>0 in a seeded order; then ARRIVE | another file replaces the open one |
| `revert.flash` | Phrase | CUSTOM: undo: lit row goes out dot by dot; redo: in dot by dot, then out | 1 | 625 | Finish | End | a row of 2 px dots on the title strip of each pane whose slice changed | undo or redo |
| `wordmark.idle` | Ambient | CUSTOM: the hover animation once, up to its resolve | 3.25 | 2031 | GiveWay | Off | header wordmark dots | 4 beats into the idle drift, then every 96 beats |
| `card.rows` | Respond | FOLLOW | 0.5 | 312 | Reverse | End | image card: row under the pointer scale 1>1.28 from its left edge, neighbours 1>1.08; its detail o 0>1 | pointer over a row of the image card |
| `layout.bar` | Respond | FOLLOW | 0.5 | 312 | Reverse | End | layout bar: the other layouts' glyphs open leftwards from the current one, width 0>26 px, o 0>1; the hairline frame o 0>0.12 | pointer over the layout glyph in the header |
| `swap.lift` | Respond | FOLLOW | 0.125 | 78 | Reverse | End | a view's strip picked up: its frame o 1>0.45; the name tag at the pointer o 0>1 | a view's title strip pressed and moved 4 px |
| `swap.target` | Respond | FOLLOW | 0.125 | 78 | Reverse | End | the frame the strip would swap with: border 0.08>0.6, landing outline o 0>1 | a dragged strip over a frame it swaps with |
| `swap.glide` | Move | GLIDE | 0.375 | 234 | Finish | End | the two frames slide to each other's place and size, each carrying the image it has, scaled (soft when enlarged, never dark); drawn sharp on landing | a strip dropped on a frame it swaps with; 3D turned on or off (its frame grows from the bottom, the others make room) |
| `swap.return` | Exit | LEAVE | 0.25 | 156 | Finish | End | the name tag slides back to its strip, o 1>0; the frame o 0.45>1 | a strip dropped where it swaps with nothing |
| `d3.fold` | Respond | FOLLOW | 0.5 | 312 | Reverse | End | 3D card: its height between the closed line and the options; the line o 1>0; the options o 0>1, dy 6>0 px, one after another; closing on a stiffer spring | 3D turned on or off (S, or the switch on the 3D card) |
| `thresh.more` | Respond | FOLLOW | 0.5 | 312 | Reverse | End | LAYERS details: height 0>rows, the thin line 0>rows; each row o 0>1, dy -4>0 px, one after another; closing on a stiffer spring | THRESHOLD pressed on the LAYERS page |
| `column.fold` | Respond | FOLLOW | 0.75 | 469 | Reverse | End | inspector cards o 1>0, dx 0>16 px (first 0.5); views widen to the rail; rail o 0>1 (from 0.5) | ⇧`, the dot in the gap beside the inspector, or a click on the folded rail (board Column A) |
| `column.handle` | Respond | FOLLOW | 0.5 | 312 | Reverse | End | fold handle, five dots: colour 0.3>1 white, halo o 0>1 | pointer over the gap between the views and the inspector |
| `view3d.glide` | Move | GLIDE | 0.375 | 234 | Finish | End | 3D camera: what is in the middle, the size and the turn, from where they are to the new view, the turn the short way round | a double click on the 3D surface; R L A P S I or FIT on the 3D strip |
| `card.name` | Respond | FOLLOW | 0.5 | 312 | Reverse | End | image card: room for the full file name opens under the name (first 0.6), then the name o 0>1, dy 4>0 px (from 0.4); closing faster, the name first | pointer over the image card's name (board NameRow, A + M1) |
| `label.list` | Respond | custom curve | 0.5 | 312 | Reverse | End | label list: height 0>H on SPRING_OUT (about 3 % past); rows below dy with it; labels o 0>1, dy 4>0 px, STAGGER apart, from 0.4; closing on LEAVE in half the length, the labels first; ▾ turns to ▴ | a click on LABEL in the CORTEX card |
| `drop.target` | Respond | FOLLOW | 0.5 | 312 | Reverse | End | drop zone over the view under the pointer: o 0>1, inset 16>10 px, the words dy 4>0 px; leaving or dropping on the same spring back | a file dragged from the list, WORKSPACE or the Finder over a view |
| `readout.glow` | Respond | FOLLOW | 0.5 | 312 | Reverse | End | cursor readout: the figure under the pointer brightens to white and a soft halo of its dots o 0>1; its key 0.4>0.7 | pointer over a reading of the cursor card (x, y, z, value, label) |
| `folder.step` | Respond | FOLLOW | 0.5 | 312 | Reverse | End | FILES list: dx 24>0 px going in (-24>0 coming out), o 0.2>1 | a double click on a folder's or a subject's name, ‹ or Esc |
| `nest.lift` | Respond | FOLLOW | 0.125 | 78 | Reverse | End | LAYERS row picked up: a lifted copy at the pointer (shadow o 0>1); its place o 1>0.3, a hung row's place a dashed slot | a layer row (or a hung row) pressed and moved |
| `nest.slot` | Respond | custom curve | 0.5 | 312 | Reverse | End | the row a carried layer would hang under: border o 0>0.6; a dashed 24 px slot opens under it, the rows below move down; closing back the same way | a carried layer row over another layer row |
| `nest.settle` | Move | GLIDE | 0.375 | 234 | Finish | End | dropped in: the row indents 0>22 px, height 28>24; pulled out, in place: indent 22>0, height 24>28 (the rows below move 4 px); “on …” on the row above o 0>1 or 1>0 | a layer dropped on another, or a hung layer pulled out (dragged, or its cut button) |
| `nest.line` | Enter | SETTLE | 0.25 | 156 | Finish | End | the thin line from the row above down to the hung row: scaleY 0>1, from 1/8 beat | a layer hung under another |
| `nest.cut` | Enter | SETTLE | 0.5 | 312 | Finish | End | the views: the look before o 1>0 while the look after o 0>1 (voxels cut away fade out, put back fade in) | a layer hung under another or taken out |
| `frame.glide` | Move | GLIDE | 0.25 | 156 | Finish | End | frame pair list: the lit frame name slides to the new one, the link line with it | , . or a click on a frame name in the frame pair list (board ThreshOn 03 A) |
| `point.ring` | Respond | CUSTOM: 12 dots out to r 16 px in 80 ms on SPRING_OUT, back to the point in 100 ms on SETTLE | 0.3125 | 195 | Finish | Off | ring of 12 dots: r 0>16>0 px, o 1>0 while closing; the tag and the region edge start as it closes | ⌥ pressed over a slice when the place can be named |
| `point.shake` | Respond | CUSTOM: open 80 ms SPRING_OUT; x −3 / +3 / −2 / 0 px over 150 ms, linear; r 16>8 px and o 1>0 in 100 ms | 0.5 | 312 | Finish | Off | ring: open, shake, half close and fade; hollow ring 16 px stays while ⌥ is held; reason card o 0>1 120 ms, 1.6 s, o 1>0 120 ms (once per file) | ⌥ pressed where no source can name the place (space unknown, no atlas) |
| `point.tag` | Enter | SETTLE | 0.1875 | 117 | Reverse | End | name tag: o 0>1, slides 4 px out from the pointer; follows the pointer unanimated; leaves in 90 ms | the pointer opened (⌥ held or latched) |
| `point.swap` | Respond | SETTLE | 0.1875 | 117 | Restart | End | tag name: the new one o 0>1, dy 4>0 px; a region crossed in under 60 ms shows no name | the pointer enters another region |
| `point.edge` | Enter | SETTLE | 0.375 | 234 | Restart | End | white 1 px edge of the region on the slices: o 0>0.9; dashed for the nearest region outside every region | a region under the pointer, or reached from ⌘K |
| `point.go` | Move | GLIDE | 0.5 | 312 | Finish | End | crosshair to the region's innermost point, 200–420 ms by distance; then a 0.10 white wash 0.6 s and the edge 2 s | ↵ (⇧↵ the other side) on a region in ⌘K |
| `region.row` | Respond | custom curve | 0.5 | 312 | Reverse | End | readout: height +26 px (REGION) or +rows × 23 px (sources) on SPRING_OUT; rows o 0>1, dy 6>0 px, STAGGER apart; closing on LEAVE in half the length | the first atlas arrives; a click on REGION |
| `atlas.page` | Move | GLIDE | 0.375 | 234 | Reverse | End | menu content x 0>−w, the atlas page x w>0; the float's width 260>400 with it | a click on Atlases › in the workspace menu; ‹ or Esc back |
| `save.state` | Respond | FOLLOW | 0.5 | 312 | Reverse | End | SAVE: yellow ground o 0>1, thin frame o 1>0; the count's place width 0>w, then its figures o 0>1; after a save the other way, from 1/4 beat in | the first edit after a save; undo back to what was saved; a save |
| `edit.dot` | Enter | SETTLE | 0.25 | 156 | Finish | End | the file's red dots (each block, its row in the tree) together: o 0>1, scale 0.6>1 | the first edit after a save |
| `saved.bloom` | Phrase | SETTLE | 2 | 1250 | Finish | End | the file's red dots: r 1>1.6>1, red>white; in the second beat o 1>0 | a save |
| `save.more` | Respond | FOLLOW | 0.5 | 312 | Reverse | End | the list under SAVE: height 0>rows; each row o 0>1, dy -4>0 px, STAGGER apart; closing on a stiffer spring (as thresh.more) | a click on +N beside SAVE |
| `save.row` | Exit | LEAVE | 0.25 | 156 | Finish | End | the row: its dot red>white when saved; height row>0, o 1>0; the +N figure changes at once | save / discard on a row of the list |
| `save.name` | Respond | FOLLOW | 0.5 | 312 | Reverse | End | SAVE widens leftwards to the name field (its right edge stays); SAVE o 1>0, the name and caret o 0>1; Esc back the same way | ⌥-click on SAVE, ⇧⌘S |
| `leave.sheet` | Enter | SETTLE | 0.5 | 312 | Finish | End | the sheet o 0>1, dy 6>0 px, the interface behind dims to 0.4; it goes o 1>0 on LEAVE in 1/4 beat | closing a folder, going to the start page or quitting with unsaved edits |
| `leave.saveall` | Phrase | SEQUENCE | 1 | 625 | Finish | End | rows saved one after another, STAGGER apart, each dot red>white; after the last the sheet leaves (LEAVE 1/4), then the leaving goes on (scene.leave …) | ↵ on the sheet |
| `browse.ask` | Respond | FOLLOW | 0.25 | 156 | Reverse | End | the browse slot's × o 1>0; “save · discard” o 0>1, dx 4>0 px; back when the pointer leaves | × on the browse slot while its file has unsaved edits |
| `save.fail` | Phrase | MOTIF NOTICE | 2 | 1250 | Finish | End | a red dot on SAVE grows once and falls back (NOTICE); SAVE stays lit; the toast in red | a file could not be written |
| `surface.morph` | Move | GLIDE | 2 | 1250 | Finish | End | FreeSurfer surface: every vertex from its place on one shape (pial, white, inflated, sphere, flat) to the same vertex on the next | a click on a word of the SURFACE strip in the 3D card |
| `roi.march` | Phrase | CUSTOM: linear: one dot pitch per beat | 1 (loop) | 625 | Runs | Off | the chosen region's dotted edge on the surface | MOTION PEN with a brush or the lasso held, or MOTION ON |
| `roi.breathe` | Phrase | CUSTOM: cosine: 100 % → 62 % → 100 % | 4 (loop) | 2500 | Runs | Off | surface colour outside the chosen region | as roi.march |
<!-- /catalog -->

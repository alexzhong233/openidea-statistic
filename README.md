# Statistic 代码统计

不只统计「有多少行」，还告诉你「哪个文件最该重构」。作为 OpenIDEA 右侧工具窗口运行，按语言、目录、文件三种维度统计行数，并给出圈复杂度、嵌套深度、最长函数与 TODO 密度；高风险文件会标在项目树上。只读项目文件，全部在本机计算，结果和面板偏好只保存在本机。

| | |
| --- | --- |
| 插件 id | `jiusi.statistic` |
| 作者 | 皓屿 |
| 许可 | Apache-2.0 |
| 插件 API | `^1.21` |
| 分类 | tools |

## 概览 · Overview

**中文** — 不只统计「有多少行」，还告诉你「哪个文件最该重构」。按语言、目录、文件三种维度统计行数，给出圈复杂度、嵌套深度、最长函数与 TODO 密度，加权成 0–100 风险分，文件列表默认按它排序。高风险文件在项目树文件名后带一行灰字，最长函数在编辑器里挂行尾标注，鼠标停上去是 Markdown 卡片。0.4.0 起把结论搬到写代码的地方：**函数名旁边直接显示 `CC 12 · 40 行`**，代码行左侧悬停能出快捷操作，视图图标上带高风险文件数徽标，项目树还能把高风险文件单独收进一个虚拟文件夹。只读项目文件，全部本机计算，不联网、不执行程序。

**English** — Line counts alone don't tell you where the problem is. Statistic measures by language, directory, and file, then derives cyclomatic complexity, nesting depth, longest function, and TODO density into a 0–100 risk score that sorts the file list by default. High-risk files carry a grey note after their name in the project tree; the longest function gets an inline annotation with a Markdown card on hover. Since 0.4.0 the conclusions move to where you write code: **`CC 12 · 40 lines` sits right next to each function name**, hover actions appear at the line gutter, the view icon carries a high-risk file count badge, and the project tree can collect risky files into a virtual folder of their own. Reads project files only, computes locally, no network, no code execution.

| | |
| --- | --- |
| 排序依据 / Sorts by | 风险分 / risk score |
| 项目树 / Project tree | 备注 · 虚拟分组（可选）/ note · optional virtual group |
| 编辑器 / Editor | 行尾标注 · 内嵌提示 · 悬停操作 / annotation · inlay hints · hover actions |
| 权限 / Permissions | `project.read` + `storage`（Low） |
| 网络 / Network | 无 / none |

## 它能做什么

| 能力 | 说明 |
| --- | --- |
| 三种分组 | **按语言**（Rust / Python / TypeScript / Java / Markdown… 40+ 种映射）、**按一级目录**、**按文件**；顶部六张概览卡给出文件数、总行、代码行、高风险文件数、注释率、TODO 数 |
| 行分类 | 总行拆成代码行、注释行、空行；按语言的整行注释前缀与块注释符号识别，跨行块注释可正确处理 |
| 复杂度 | 每个代码文件给出圈复杂度近似（`CC = 1 + if/for/while/case/catch/&&/||`）、最大嵌套深度、最长函数行数与起始行、TODO / FIXME 数 |
| 风险分 | 按复杂度、超长函数、超长文件、深嵌套、TODO 密度加权成 0–100 分，文件列表默认按它排序；可只看高风险 |
| 项目树备注 | 高风险文件在文件名后跟一行灰色小字「1204 行 · CC 37 · max 96 行」，不用悬停就能横向比大小（API 1.7） |
| 项目树标注 | 高风险文件在项目树上带感叹号徽标（≥70 分是双叹号），悬停显示「多少行 · CC 多少 · 最长函数在第几行」 |
| 编辑器行标注 | 在最长函数的起始行挂一条标注，悬停是 Markdown 卡片，列出风险分、总行、圈复杂度、嵌套深度与 TODO 数（API 1.16）；标注在行尾，不盖代码 |
| 点击跳转 | 点文件行直接跳到该文件最长函数的起始行，不用自己找 |
| 面板内设置 | 排除目录（逗号分隔，失焦即重扫）、恢复默认、分组切换、排序切换（总行/代码/文件数/风险/复杂度/TODO/名称）、只看高风险 |
| 设置面板 | 排除目录默认值、单文件最大字节数（默认 2 MiB）、是否包含隐藏文件、是否显示状态栏、项目树标记开关、超长文件 / 超长函数 / 高复杂度三个阈值 |
| 状态栏 | 常驻显示总行数，点击即刷新；可关闭 |
| 命令面板 | `Statistic: 重新统计`（`Alt+Shift+S`，macOS `Meta+Shift+S`）、`切换分组`、`清除缓存并重扫` |
| 大项目 | 扫描跑在可取消的长任务里，每 200 个文件报告一次进度；上限 20,000 个文件、文件列表保留风险最高的 5,000 个，超出会在面板里明确提示结果不完整 |
| 内嵌提示 | 打开文件时在每个函数名右侧显示 `CC 12 · 40 行`，超标的那部分标成警示色；不用切面板、不用悬停，扫一眼就知道该从哪个函数下手（API 1.3） |
| 悬停快捷操作 | 鼠标停在明显超标的函数上，行左侧出现「查看详情」「加入排除」，就地处理，不用回面板找（API 1.21） |
| 视图徽标 | 右侧工具窗口的图标上直接显示高风险文件数，100 个以上显示 `99+`；不开面板也知道今天该不该点进去（API 1.21） |
| 项目树虚拟分组 | 可选：把高风险文件从原位置「投影」到一个名为「高风险文件」的虚拟文件夹里集中看，原文件不动、不复制（API 1.21，**默认关**） |
| 实时诊断 | 可选：把超标函数直接标成编辑器里的波浪线，悬停给出「CC 12，阈值 8」这类说明（API 1.21，**默认关**，见下） |

**复杂度口径**：文本级近似，不建语法树。分支按关键字计数、嵌套按括号深度（缩进语言按每 4 空格折算）、函数长度靠「函数头 + 大括号配对」识别；字符串与行尾注释会先剔掉，但宏生成代码、模板插值这类结构仍可能误判。它适合「一眼看出哪个文件不对劲」，不替代 SonarQube 这类完整静态分析。文档、配置、JSON 不参与复杂度计算，风险分固定为 0。

**为什么「实时诊断」和「项目树分组」默认是关的**：这两个都会**改变你已经习惯的画面**——诊断会往代码里加波浪线，项目树分组会往树里插一个原本不存在的文件夹。插件不该在用户没要求的时候改他的编辑器长什么样。想要就自己去设置里打开，开关都只有一行。

诊断另有一条保守规则：只报**超过阈值 1.5 倍**的函数（阈值默认圈复杂度 8，也就是 CC > 12 才标）。刚打开就满屏波浪线，没人会留着它。同理，项目树分组在**高风险文件少于 3 个时不插文件夹**——为两个文件多造一层目录，纯属添乱。

**明确不做**：不联网、不执行任何程序、不写项目文件、不上传任何统计结果、不做 Git 历史统计、不做完整的代码质量规则检查。

## 安装

已上架 OpenIDEA 社区插件市场：

- **市场安装**（推荐）：`Settings › Plugins › Available` 搜索「Statistic」或「代码统计」。
- **从包安装**：`Settings › Plugins › Install from Disk`，选 `jiusi.statistic-0.4.0.oiplugin`。

首次打开「代码统计」面板会自动扫一次；之后优先显示本机缓存的上一份结果，点「刷新」或状态栏才会重扫。这样打开面板不会每次都卡在扫描上。

## 隐私与权限

插件只申请两项**低风险**能力，安装时会逐项列出：

| 能力 | 风险 | 用途 |
| --- | --- | --- |
| `project.read` | Low | 通过 `Project::find_files("**/*")` 列出项目文件、`Project::read_file` 读取文本内容、`Project::root` 计算相对路径，并用 `decorations.set_file` 给高风险文件加项目树徽标。**只读**，不调用 `write_file`，不读项目外的路径 |
| `storage` | Low | 保存上一份统计结果与面板偏好（分组、排序、排除目录）。数据留在本机，卸载即删除 |

没有 `net:`、没有 `process:`、没有 `editor.write`、没有 `vcs.*`、没有 `fs.read:`。面板跑在沙箱 iframe 里，本身没有网络权限，也不申请剪贴板能力。

**统计口径**：`find_files` 会跳过 IDE 忽略/排除的文件（含 gitignore）；插件另按设置排除常见构建目录；含 NUL 的二进制文件和超过大小上限的文件会被跳过并在页脚显示跳过数量。行分类是启发式的，不解析字符串字面量——`"// not a comment"` 这类内容可能被算成注释行，它适合看项目规模，不适合当审计数据。多项目同时打开时，统计第一个项目，面板标题会显示项目名。

## 使用

1. 安装后在右侧工具窗口打开「代码统计」，首次会自动扫描。
2. 点「刷新」重新统计；`按语言 / 按目录 / 按文件` 切换分组，下拉框切换排序。
3. 「按文件」下每行两段：第一行是完整路径与风险分，第二行是「总行 · 代码 · CC · 最长函数 · 嵌套 · TODO」。
4. 点任意文件行，直接跳到它的最长函数起始行；勾上「只看高风险」只剩 45 分以上的文件。
5. 「排除的目录」输入框里改完失焦即重扫；「恢复默认」回到设置面板的默认值。
6. 底部页脚会显示注释行、空行、总体积、跳过的文件数、是否达到 20,000 文件上限、以及权限错误原因。
7. 在编辑器里打开任意代码文件，函数名右侧会显示 `CC 12 · 40 行`；鼠标停在超标的函数上，行左侧出现快捷操作。想让它别出现在某些文件里，见下面「内嵌提示与诊断的范围」。
8. 想看「高风险文件都在一起」的样子，去设置里打开「项目树分组」；工具栏图标上的数字是高风险文件数，点它直接进面板。

分组表用固定列宽自适应面板宽度，过长的分组名会省略（悬停可看全名与空行、体积）；占比列显示「百分比数字 + 进度条」，百分比是该分组总行占项目总行的比例。项目树标记默认开启，可在设置里关掉。

设置面板（`Settings › Plugins › Statistic 代码统计`）给的是**默认值**；面板里改过的排除目录写入本机并覆盖默认值，卸载插件时一并删除。

## 开发

需要 Rust 与 `wasm32-wasip2`：

```sh
rustup target add wasm32-wasip2
cargo test                                    # 纯逻辑 + mock host 测试
cargo build --release --target wasm32-wasip2
mkdir -p dist && cp target/wasm32-wasip2/release/openidea_plugin_statistic.wasm dist/plugin.wasm
```

Windows 上如果 MSVC 链接器被 Git Bash 的 `link` 抢占，改用 GNU 工具链：`cargo +stable-x86_64-pc-windows-gnu build --release --target wasm32-wasip2`。

### 打包与签名

```sh
python scripts/oiplugin.py check .
python scripts/oiplugin.py pack . --key .keys/jiusi.key --publisher jiusi \
  --out dist/jiusi.statistic-0.3.0.oiplugin
python scripts/oiplugin.py verify dist/jiusi.statistic-0.3.0.oiplugin
```

`jiusi` 这个 publisher 前缀与 registry 里的 `publishers/jiusi.toml` 一致，签名用的是同一把私钥；**不要重新生成密钥**，否则用户会看到签名者变更。

### 结构

```
plugin.toml            清单：能力、命令、快捷键、视图、设置、状态栏
settings.schema.json   8 项设置默认值
src/lib.rs             插件入口：扫描编排、快照、命令、视图消息、状态栏、项目树标记
src/scan.rs            纯逻辑：语言映射、行分类、复杂度指标、风险评分、聚合、单元测试
src/prefs.rs           设置读取与面板覆盖
web/index.html         沙箱面板：无外部资源，靠 postMessage 与 WASM 通信
icons/                 插件图标（明暗）与视图图标
scripts/               打包、签名、校验、本地安装状态
vendor/                SDK v0.1.58 源码快照（API 1.21，保证离线可构建）
dist/plugin.wasm       构建产物
```

界面在沙箱 iframe 里运行，**没有网络权限**，所有数据都由 WASM 侧推过去；页面只负责渲染与交互。直接用浏览器打开 `web/index.html` 会显示一组假数据，方便调样式。

## 上架

已上架 [OpenIDEA 社区插件市场](https://github.com/l0ng-ai/openidea-plugins)，条目为 `plugins/jiusi.statistic.toml`；条目上的 `suggest` 会让插件出现在含 `pom.xml` / `package.json` / `Cargo.toml` 等构建文件的项目下「Suggested for This Project」。`0.1.1` 的版本记录保留在 index 里，老版本 IDE 仍能取到它。

完整流程见 `docs/PUBLISHING.md`：先发 GitHub Release 并上传 `.oiplugin`，再把 `publish/plugins/jiusi.statistic.toml` 加进 `l0ng-ai/openidea-plugins` 并提 PR。CI 会下载附件核对 sha256、验签并跑 `openidea-plugin check`。

## 路线图

- **0.3.0 · 已完成**：项目树备注（`decorations.set-file-note`，API 1.7）把「1204 行 · CC 37 · max 96 行」写在文件名后；编辑器行标注（`decorations.set-markdown`，API 1.16）在最长函数起始行挂一张 Markdown 卡片。两者都能在设置里单独关掉。
- **0.4.0 · 已完成**：把结论搬到写代码的地方——内嵌提示（`inlay-hints`，API 1.3）在每个函数名旁显示 `CC 12 · 40 行`；悬停快捷操作（`hover-actions`，API 1.21）；视图徽标（`views.set-badge`）显示高风险文件数；项目树虚拟分组（`projectViewPanes`）与实时诊断（`diagnostics`）——这两项**默认关闭**。
- **0.5.0 · 计划**：把每次统计留成本地快照，做「本周 vs 上周」的行数与复杂度趋势对比；按目录钻取。
- **0.6.0 · 计划**：用 `decorations.set-file-icon`（API 1.8）给高风险文件换图标。
- 长期：把结果导出成表格文本、排除规则模板。

## 交流

技术交流Q群：700072697

## 许可

Apache-2.0。

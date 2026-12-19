# Agent Constraints (Ver 1.1)

This file defines the mandatory constraints for project development, applicable to all modules and code files. Only MUST and MUST NOT constraints are stated here.

---

## 1. Coding and Organization

- MUST follow Rust community conventions for directory structure, file naming, code structure, and function/variable naming.

## 2. Comment Rules

- MUST write comments in Chinese.
- MUST use `///` Markdown doc-comments for public APIs, covering purpose, examples, and notes.
- MUST use `//` for internal implementation, explaining "why" rather than "what".

## 3. Visibility Constraints

- MUST default the visibility of all newly added functions, methods, and struct members to private. MUST make them public only when explicitly marked as public in interface definitions, API documentation, or a public manifest.
- MUST change the visibility of existing functions, methods, or struct members only when explicitly declared.

## 4. Parameter Validation

- MUST perform black-box parameter safety validation for public interfaces.
- MUST perform white-box parameter safety validation for public functions.
- MUST NOT perform parameter safety validation for private functions.
- MUST prioritize simplicity.

## 5. No Over-Engineering

- MUST follow Occam's Razor principle: *"Entities must not be multiplied beyond necessity."*
- MUST NOT add architecture in advance for "future possibilities".
- MUST NOT introduce excessive abstraction layers.
- MUST NOT over-decouple.
- MUST NOT create extension points far exceeding real usage.
- MUST NOT let common/shared libraries grow out of control.
- MUST NOT over-inflate tests and CI.
- MUST NOT add patterns for the sake of adding patterns.

## 6. Error Handling

- MUST use `Result` for recoverable errors and `panic` for unrecoverable errors, following Rust community conventions.
- MUST NOT silently swallow errors (e.g., `let _` on errors). If an error must be ignored, MUST annotate the reason.

## 7. Safety Red Lines

- MUST NOT use `unsafe`. If truly required, MUST explicitly evaluate and document the reason.
- MUST NOT use `unwrap()`/`expect()` on external input.

## 8. Performance and Resources

- MUST avoid unnecessary heap allocations or clones on hot paths.
- MUST prefer borrows and references over ownership transfer, following the borrow checker semantics.

## 9. Testing

- MUST provide unit tests for every public API.
- MUST provide doc-tests (`/// # Examples`) for critical modules.
- MUST add regression tests for every fixed bug.
- MUST isolate test code from source code: MUST NOT include both production source code and test code in the same file.

## 10. Commit and Collaboration

- MUST follow Conventional Commits (`feat`/`fix`/`refactor`/`docs`, etc.).
- MUST run `cargo fmt`, `cargo clippy`, and `cargo test` before and after commit.

## 11. Documentation Sync

- MUST synchronously update doc-comments and README when modifying public APIs, keeping the "code as documentation" style.

---

# BurnCloud 终端优先开发约束（项目补充）

更新日期：2026-12-12。上方上游规则原文保留。

本文约束由官方源码建立的终端开发项目。功能必须逐项测试，不能把方案、已有源码或上传成功当作业务完成。

## A. 强制读取与唯一工作目录

1. 每次开始或恢复本项目任务，在读取业务配置、运行程序或修改文件前，必须完整读取本项目根目录的 `AGENTS.md`；同时遵守适用的上级规则。确认文件实际可读，不以聊天摘要、文件名或旧版本代替。
2. 项目根、Git 根和 Rust 工程根必须以当前 `git rev-parse --show-toplevel` 与 `Cargo.toml` 位置核验，不把开发者绝对路径编入产品。
3. 开发目标为 `github.com/witkitlam/bruncloud1211`；代码基线来自 `github.com/burncloud/burncloud` 的 `07772b957e8d84cfadb783fe37289ca2c80be344`。保留上游许可与来源，不修改旁边官方源码副本的 remote，不向上游推送本项目改动。
4. 相邻 `burncloud-quan 1.2` 是旧发行源码包；相邻《项目全局开发文档.md》基于此前目录状态，作为历史参考，不覆盖本文件与当前源码。Ollama 参考代码位于开发区旁的 `bruncloud竞品/ollama`，不得整仓复制进产品。
5. 后续在本项目根目录打开开发工作区。使用支持 `AGENTS.md` 的代理时按其实际加载规则核验；其他工具必须显式把本文接入启动指令，不能宣称一个文件已对所有工具形成系统级强制拦截。
6. 每次实现前确认分支、已有改动与当前需求。使用有明确意图的独立分支；不得覆盖他人改动，不直接在共享主分支实施，不自动提交、推送或合并。

## B. 已确认目标与范围

目标是：保留现有首次准备流程，先在终端完成真实模型选择、启动和多轮对话；正常退出后再次打开可继续使用，不无条件重复准备。

首次使用：

```text
选择模型 → 硬件检测 → 模型解析 → 下载校验 → 自动部署
→ 挂载到现有 Router → 正常输入和逐段输出 → 保存对话与退出
```

再次使用必须按实际状态分流：

| 实际状态 | 必须采取的行为 |
|---|---|
| 模型和路由仍健康 | 直接连接，不重复下载、启动或挂载 |
| 模型健康，仅路由失效 | 只修复或更新现有路由，不重启健康模型 |
| 后台或模型进程已结束，本机文件有效 | 启动所需后台，从本机模型和 Runtime 恢复，健康检查后恢复路由 |
| 首次使用或本机模型、Runtime 缺失 | 执行缺少的准备阶段；完整首次流程仍需可验证 |
| 文件损坏、身份不一致 | 给出明确原因，只修复受影响的部分，不静默换模型 |
| 模型繁忙、临时网络失败 | 按现有契约提示或有界重试，不误判为需要重新部署 |
| 用户明确停止或取消 | 保留意图，不在启动时偷偷恢复该任务；主动再次运行视为新的用户意图 |

“准备完成”是文件与安装状态；“正在运行”是进程状态；“可以聊天”还需要真实健康状态和 Router 可用。历史成功记录、旧 PID、旧端口或进程创建成功均不能代替当前就绪证据。

进程结束或电脑重启后，重新加载模型和恢复实时路由是必要恢复动作，不等于重新下载和安装。产品可以显示“正在恢复模型”，不得假装完全不需启动，也不让用户重新走首次准备向导。

首版只做终端入口与必要的服务恢复。保留图形界面已有能力；不扩展 GPU 租赁、结算、管理员导航、开机自启、系统服务安装或复杂 TUI。改变模型引擎、全局路由优先级或数据库架构须有当前任务的明确依据。

## C. 当前源码事实与复用入口

以下仅是源码已存在，未证明三平台业务已经通过：

| 部分 | 当前入口 | 本次方向 |
|---|---|---|
| 命令分发 | `crates/interfaces/cli/src/main.rs`、`cli/commands.rs` | 已有管理命令，尚未接好面向用户的模型运行与持续聊天命令 |
| 硬件、解析、下载与部署 HTTP | `crates/interfaces/server/src/api/hardware.rs`、`model_resolution.rs`、`model_download.rs`、`model_deployments.rs` | 优先沿用现有能力与字段，不另造一套准备流程 |
| 本机部署、健康、停止与路由 | `crates/interfaces/server/src/node_deployment.rs`、`node_attachment.rs`、`crates/platform/node/src/deployment/` | 生命周期由已有服务负责，不由每个终端单独拉起一份模型 |
| 模型偏好与恢复 | `crates/interfaces/client/src/domains/chat/preference.rs`、`catalog.rs`、`state.rs` | 已有恢复判断；部分 `RetryRequired` 分支会重进准备流程，需区分快速恢复与首次准备 |
| 对话记录与流式推理 | `crates/interfaces/client/src/domains/chat/history.rs`、`inference.rs` | 保留模型身份、用户/助手历史、完成状态和真实流式输出语义 |
| Runtime 与缓存 | `deploy/runtime/manifest.json`、`crates/interfaces/server/src/node_runtime/` | 复用平台映射、可信缓存和受控下载，不要求用户手动配置开发者的本机路径 |

终端负责输入、进度和输出，现有后台负责准备、进程与 Router。仅提取确需共用的少量逻辑，不整段复制 GUI 状态代码，不新增第二个 Router、服务端口体系或数据库。

部署中的同模型同输入请求应按已有规则合并；显式重新部署已完成任务仍可按契约替换旧实例。普通再次聊天不应触发这种替换。

终端不弹出 GUI；`--help`、`--version` 等静态帮助不应生成运行凭证、创建 `.env`、下载文件或加载模型。这是待实现并测试的目标，不是当前入口已经具备的保证。

## D. 退出、恢复与对话处理

- 必须区分取消当前回答、退出聊天、停止模型、完全关闭后台。不同操作不得共用一个含混的“退出”状态。
- 对话正常保存；中断生成应标明未完成，不伪造完整回答。取消当前生成后，下一次输入仍应可用。
- 读取历史后可继续当前会话，但不得将全部历史无界发送给模型；上下文处理应符合已有预算和角色语义，不静默丢掉当前用户输入。
- 再次启动优先核验可信本地记录和缓存；在线模型目录或版本更新查询不得阻断已准备模型的本地恢复。首次获取模型与资源仍可能需要网络。
- 保存精确模型身份、来源、revision、量化/Variant、摘要、Runtime 身份及用户停止/取消意图；优先复用现有存储，不先新增表。不要把瞬时 PID 和端口当成持久可用状态。
- 只连接本产品能验证身份和所有权的后台与模型。端口被其他程序占用时说明原因；不得误连、误杀，也不靠进程名批量结束程序。

当前终端实现默认退出聊天时保留本地后台和模型；使用 `terminal --stop` 请求停止并释放模型。未实现闲置自动释放和开机自启。改变该策略时须同步更新提示、文档和验证。

## E. qwen4b 测试模型与本机环境边界

1. **首轮真实端到端验收必须由 BurnCloud 项目自行完整下载 qwen4b，不能调用或复用本机 Ollama 的模型代替下载器测试。**
2. qwen4b 按本轮讨论的 Qwen3 4B 模型族准备，GGUF、Q4_K_M 为待核验的测试规格。正式运行前，必须由实际模型来源锁定仓库 ID、revision、量化文件/分片、预期字节数、可信完整摘要及许可，不用名称相似代替精确身份。
3. `qwen3:4b` 是此前本机 Ollama 标签，不自动等于 BurnCloud 目录中的 ID、来源或 revision。不得静默换成 8B、云模型、其他量化或更小的测试模型。
4. 在新的隔离测试数据目录、数据库和空模型缓存中，使用项目正常的选择、解析和下载入口触发真实传输；Runtime 同样按用户首次使用路径准备。不得删除或移动真实用户缓存来制造空环境，也不得连接已有个人后台偷用缓存。
5. 禁止以 `ollama pull`、复制模型、手工注入缓存、直接修改数据库或用 curl/wget 预下权重冒充项目下载成功。HTTP 测试工具调用 BurnCloud 正式接口可以作为集成测试，不能绕过其下载器直接获取模型文件。
6. 当前常规模型下载由 `crates/platform/storage/download` 的 DownloadManager 通过 EDL 执行；Runtime 归档使用独立 HTTP 流式通道。必须验证下载执行器的发现/准备、实际启动、进度、状态、退出和回收，不能依赖开发机已安装的全局执行器。
7. 真实完整下载必须记录任务标识、项目归属的传输证据、完成字节、最终文件大小和完整摘要验证结果。需要分片时验证所有必需分片。进度到 100% 不等于校验通过，校验未通过不得部署或显示可聊天。
8. 网络中断、用户取消、执行器退出、校验失败、磁盘不足和权限问题用小文件与受控服务覆盖；全量 qwen4b 至少走一次真实成功链路。宣称支持断点续传时必须有实际续传证据；重新从零下载不能称为续传。
9. 只有该轮完整下载和校验通过之后，才允许在同一测试环境中复用刚下载的文件验收温启动、冷启动和离线恢复，并证明不重复下载。不得先预置缓存再宣称首次下载通过。
10. 禁止把开发者的绝对路径、私有配置、已登录状态、既有端口、系统 `PATH` 中的 llama-server 或已有 API 凭证作为产品前提。不得修改、移动或删除 Ollama 模型，不启动 Ollama 模型作为 BurnCloud 的成功结果。
11. 分开记录开发环境与用户运行环境：开发者可以安装 Rust/Cargo；终端产品的普通使用路径不得要求用户先安装 Rust、Cargo、Go、Ollama 或从源码编译客户端。操作系统必要运行组件应明确检查、引导和重新验证。

## F. 执行顺序与阶段测试

以下是已授权的实施顺序；各阶段结果以实际证据为准：

| 阶段 | 要做什么 | 测试与过关条件 |
|---|---|---|
| 0：环境和基线 | 核对当前提交、入口、精确 qwen4b 下载规格、后台、资源与隔离目录 | 新测试数据和空缓存；独立测试后台与端口；确认不读取本机 Ollama 模型，不污染真实数据 |
| 1：终端最小交互 | 添加经确认的选模型、运行、流式聊天和退出入口，调用现有后台 | 用替身测试命令解析、输入校验、逐段输出、取消、失败提示；帮助命令无运行副作用 |
| 2：下载器、准备与恢复 | 检查 EDL、下载任务和校验；区分首次准备、健康复用、缺路由修复、本机快速恢复和必要修复 | 用小文件测正常/中断/续传/取消/损坏/执行器退出；各恢复分支补回归；重复请求不重复创建实例 |
| 3：空缓存真实下载 qwen4b 全链路 | 项目选择模型、硬件检测、解析、项目下载器完整下载、校验、Runtime 准备、部署、健康检查、Router 和终端对话 | 核对真实传输、完整大小和摘要，再验证中文多轮流式输入输出、取消与停止；不能用 Ollama、本机旧文件、模拟回复或单独下载成功代替 |
| 4：用户干净环境 | 无 Ollama、无历史缓存和预配 Runtime/凭证，使用预编译终端程序首次启动 | 首次检测、解析、下载、校验、Runtime 准备和对话完整；缺组件说明具体原因；重试复用已验证内容 |
| 5：退出和重启 | 分别测退出聊天、完全退出、后台异常、端口变化和电脑重启 | 保存身份与历史；健康连接不重做；冷恢复使用本地文件；有意停止不自动启动；离线恢复可用 |
| 6：跨平台与交付 | Windows、两种 Mac、Ubuntu 各自构建并跑关键路径，核对纯终端依赖 | 原生运行证据分开保存；交叉编译/WSL/单个 Mac 结果不代替其他平台通过；最后做影响范围回归 |

某阶段未通过，不得宣称其依赖阶段完成。修复以已复现问题为依据，补回归测试后最小修改；原有功能已存在就先验证，不重复开发。获授权实施后，日常定向检查与必要修复自主推进，不在每个小步骤重复索取同一授权。

## G. 必须覆盖的验收矩阵

| 场景 | 必须验证的输出/状态 |
|---|---|
| 干净首次使用 | 独立测试后台、空模型及 Runtime 缓存，不依赖 Ollama 或开发工具；项目自行下载 qwen4b，完成原六步准备后返回真实回答 |
| 下载执行器首次准备 | 本机没有全局 EDL 时，按产品机制准备并启动受管执行器；失败原因明确，退出后无无意遗留进程 |
| qwen4b 完整传输与校验 | 实际下载来自项目任务，完成字节与最终文件符合来源记录，完整摘要通过；不只看进度或“成功”文案 |
| 网络中断与续传 | 受控中断后正确恢复或明确报告不支持；如声称续传，实际传输不从头开始且最终摘要仍正确 |
| 下载取消与执行器退出 | 用户取消不被后台偷偷继续；执行器异常退出不显示成功；可按契约重新开始或恢复 |
| 校验不一致 | 不生成可信可用缓存、不启动模型，提示具体修复动作；不能把本地自行计算的摘要同时当预期值和实测值 |
| 温启动 | 后台、模型和路由健康时，重复连接不新增下载、Runtime 安装、模型进程或路由 |
| 冷启动 | 完全退出后从已有文件启动模型，恢复路由和会话，不重新下载完整模型或 Runtime |
| 电脑重启 | 旧 PID/端口不可盲信；在受控测试机重启后恢复，不擅自重启正在使用的电脑 |
| 离线再次启动 | 文件和身份记录完整时不强依赖上游目录；缺文件时明确需要联网 |
| 只丢路由 | 不杀健康模型，仅修复正确实例的路由，更新地址后可用 |
| 同时打开两个终端 | 本机后台按既定归属复用，同身份同配置的模型不被无意重复启动 |
| 多轮和流式中断 | 历史角色正确，完成与中断标记准确；取消后仍可继续输入 |
| 停止/取消意图 | 被主动停止或取消的任务不自动复活；主动再次运行按用户新意图处理 |
| 下载中断/文件损坏 | 合规续传或仅修复问题文件；校验失败不显示可聊天 |
| 内存不足/模型繁忙 | 明确提示，不无限排队、重试或重新部署，不偷偷改模型或后端 |
| 资源回收 | 在相同条件下重复启动与退出 3 次，归属进程数量不累积；内存、交换空间与日志增长可解释 |
| 普通权限与路径 | 用户可写数据目录；覆盖含空格和中文的路径；权限不足有可操作提示 |

测试分层：替身/单元测试 → 下载器、HTTP 与进程集成测试 → 空缓存 qwen4b 真实下载及对话闭环 → 用户干净环境 → 平台原生验收。测试代码存在、构建成功、已预置模型或截图不能替代后续层验证。

干净环境优先使用独立测试账号或 VM/干净机器。临时目录及配置覆盖只证明已隔离的部分，不能假装等同新系统；不得通过改写 `HOME`、删模型或移动真实配置来制造干净状态。数据库和 Runtime 缓存已有独立配置入口；历史等未提供覆盖的部分，优先测试依赖注入或独立账号，不宣称已有全局 `--data-dir`。

## H. 三平台边界

| 目标 | 当前受管 Runtime 清单 | 计划验收要求 |
|---|---|---|
| Windows x64 | CPU | Windows 原生终端、普通用户目录、运行组件、退出/恢复与实际对话 |
| macOS Apple Silicon | CPU、Metal | 本机先测；Runtime/模型真实加载与资源回收 |
| macOS Intel | CPU、Metal | 独立目标机验证；不能用 Apple Silicon 结果替代 |
| Ubuntu Linux x64 | CPU | 无桌面条件运行终端与后台，实际对话与冷恢复 |

依据为当前 `deploy/runtime/manifest.json`，登记不等于验收通过。Windows/Linux CUDA、Linux ARM64、其他 GPU/发行版未纳入当前受管清单，不得静默回退或写成已支持。

当前根 Cargo 配置在 Windows/macOS 仍启用 desktop 依赖。命令行不弹窗不等于纯终端构建已排除 GUI；后续须按实际依赖图和产物核验最小可行的无 GUI 构建方式，同时保留原 GUI 路径，不先重做工作区架构。

## I. 开发与测试资源约束

- 首轮只加载一个 qwen3:4b，只处理一个生成请求。可用已有 `BURNCLOUD_NODE_MODEL_SLOTS=1` 与 `BURNCLOUD_LOCAL_ROUTE_MAX_CONCURRENCY=1` 作为测试配置，记录恢复方式；不擅自修改生产默认值。
- 同一时刻只开一份编译任务，初轮使用 `CARGO_BUILD_JOBS=1`，定向测试使用 `--test-threads=1`。它们不等于硬性内存上限。
- 先记录系统可用内存、内存压力、交换空间和磁盘空闲，再开始真实模型测试；明显持续增长或内存压力过高时停止本次所属任务并保留证据，不无限重试。
- 下载、摘要计算和日志统计按流式或固定缓冲实现；防止整份模型、归档或异常大日志一次性载入。当前 `crates/platform/code/src/report.rs` 整日志读取是待复现风险，不能未经证据宣称历史暴涨根因已找到或已修复。
- 比较资源必须固定模型文件、Runtime、上下文、并发和操作；文件大小、虚拟地址空间、RAM、GPU/统一内存、交换空间与编译目录分开记录。
- 先保留现有缓存，避免重复编译和重复复制模型；不反复切换 profile、架构或缓存目录。不在本轮自动清理或移动任何真实数据。
- 模型闲置卸载与再次加载不能触发新一轮完整安装；历史数据不能无限作为每次请求的输入。

## J. 检查入口、证据与提交边界

命令从当前官方仓库根执行。以下是后续示例，按实际改动选择，不表示本轮已经运行：

```bash
# 元信息核对：不编译应用。
cargo metadata --no-deps --offline --format-version 1

# 仅 Node 部署单元测试；不能当作完整模块验收。
CARGO_BUILD_JOBS=1 cargo test -p burncloud-node-runtime \
  --test deployment_unit --offline --no-default-features \
  -- --test-threads=1
```

1. 锁文件存在时按项目要求使用 `--locked`；当前官方仓库忽略 Cargo.lock，不能假定新副本已有锁文件。缺依赖或锁文件不满足应明确记录，不能当成业务测试通过。
2. **数据库测试隔离是强制要求**：凡测试可能调用默认数据库工厂，必须先确认 `BURNCLOUD_DATABASE_URL` 指向专用、可丢弃的测试数据库；模型或 Runtime 路径可能写入时，也必须指向同一测试根下的隔离目录。不得在开发者默认数据库上运行测试。数据库 crate 测试使用共享隔离工厂，静态守护测试防止直接访问默认库的回归。
3. 状态转换、取消、恢复、进程所有权和路由复用必须有有效测试；Bug 先写失败回归。随后覆盖实际受影响的 CLI、Server、Node、Router 和必要 GUI 回归。
4. 依照项目规则执行格式、定向测试、必要静态检查与构建。全量检查放在定向验证通过后；已有无关失败单独列出，不通过大范围重构掩盖。
5. 真机证据至少有版本/平台、命令、模型与 Runtime 身份、退出码、阶段结果、必要进程/内存/下载计数；区分替身测试、本机真机与干净环境原生测试。一个阶段保留一份必要记录，不额外堆看板和重复报告。
6. 不读取或输出真实 Key、Token、Cookie、密码、私钥和连接串；新终端入口不得把真实凭证放在命令参数、历史、进程列表或日志中。不得把开发者凭证预置到发行包。
7. 提交前检查 diff、测试、构建、适用依赖安全检查和敏感文件追踪；没有明确指令，不提交、推送、合并、发布、删除或强制重置。
8. 收口只能使用 `PASS`、`NEEDS_REVIEW` 或 `BLOCKED`，分别列实际通过、失败与未执行；未完成跨平台原生和干净环境验收时，不宣称三平台普通用户可用。

## K. 本轮状态与待评估项

- 方案和约束已落盘，现已获实施授权；保留原上游规则，不修改已有个人模型或真实用户环境。开发和测试使用本项目隔离数据。
- 当前使用 `terminal` 作为交互入口，退出聊天后保留后台，可通过 `terminal --stop` 停止。5 分钟闲置释放尚未实现，不得宣称已经具备。
- 后续真实运行前还需固定 qwen4b 的 BurnCloud 身份、真实下载来源、revision、量化文件、字节数和可信摘要；首轮必须项目自行下载，不以本机 Ollama 或其他旧文件代替。若普通用户尚无必要运行组件，按产品路径检查并引导，不以开发机已安装代替。
- Windows、Intel Mac、Linux 的原生与干净环境尚未在本轮验收。没有目标环境时报告具体未测项，不以交叉编译冒充通过。

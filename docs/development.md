# 开发、接口与维护

## 构建

准备 Rust 1.99.1、Node.js 24、pnpm 12.6.0、Python 3.11 或更新版本。Rust SDK 和前端依赖由锁文件固定，独立构建不需要修改宿主源码。

```sh
pnpm --dir frontend install --frozen-lockfile
pnpm --dir frontend test
pnpm --dir frontend lint
pnpm --dir frontend typecheck
pnpm --dir frontend build
cargo fmt --manifest-path backend/Cargo.toml --check
cargo clippy --manifest-path backend/Cargo.toml --all-targets --locked -- -D warnings
cargo test --manifest-path backend/Cargo.toml --locked
cargo install --locked --git https://github.com/zyycn/codex-proxy-rs.git \
  --rev "$(python3 scripts/verify-package.py --sdk-rev)" codex-proxy-plugin-cli --root .tools
PLUGIN_CLI="$PWD/.tools/bin/cpr-plugin" bash scripts/package
```

输出在 `dist/`。打包前用锁文件复核 `gateway-plugin-sdk` 与 CLI 的固定提交。打包器写入协议号，脚本核对 RPC v9、插件标识、版本、目标平台、程序与 Web 资源摘要后再移入输出目录。仍须在目标宿主实测握手与页面。资源受限时设置 `CARGO_BUILD_JOBS=1`。Linux 发布包要求 glibc 2.34 或更新；运行平台与包清单必须匹配。

`pnpm --dir frontend dev` 提供有明确标记的模拟预览，不调用真实账号。`?theme=dark` 切换模拟深色主题。生产页面使用宿主桥与主题，构建产物不包含模拟数据。

## 实现边界

- `detector`：固定算法、成套参数校验与模型别名归一；金样比较误差上限 1e-9
- `context` / `model`：完整上下文与指定账号的受管模型流，保留取消、超时和有限重试
- `jobs`：手动/巡检共用队列、全局六挑战并发及每账号互斥
- `storage`：宿主私有状态，索引与 gzip 压缩详情分开，精确版本写入；每账号最多四十次
- `api`：管理页面接口与只读账号/分组目录，清空有范围校验

清单声明 `management` 与 `maintenance`，无请求中间件、调度策略或账号修改能力处理器。`maintenance` 提供队列执行与计划到期检查；每次最多消费6个账号，下一次维护取得新的宿主权限快照。不创建自有账号、Key或分组，没有手动任务和已到期计划时不请求模型。

状态每个命名空间受宿主 16 MiB 总量、每值 256 KiB 限制；达到容量时显式报错，不静默截断详情。账号删除后其历史仍在宿主实例私有数据中，页面只显示现有账号；删除插件实例会删除其全部私有数据，停用会保留。

后台请求使用选定 Client Key 的预算和账号范围；插件不保存管理员密码、Client Key 原文、OAuth Token 或代理凭据。请求失败信息不复制原始上游正文，以免账号材料进入历史。

## 管理接口

以下为 `window.codexProxyPlugin.request` 使用的相对路径，只能通过已登录的宿主管理桥访问：

| 方法 / 路径 | 输入 / 用途 |
| --- | --- |
| `GET api/snapshot` | 账号、分组、非秘密 Key 目录、任务进度及历史摘要 |
| `POST api/models` | `{clientKeyId}`，该 Key 可见模型 |
| `POST api/run` | `{accountIds, groupId, clientKeyId, model, reasoningEffort?, concurrency}`，1–200 个不同账号，concurrency 为 1–3 |
| `POST api/cancel` | `{accountIds}`，停止队列与执行中的检测 |
| `POST api/record` | `{accountId, id}`，完整检测详情 |
| `POST api/clear` | `{accountIds}`，清空指定账号历史 |

成功直接返回业务 JSON；错误为 `{error: {code, message}}`。`groupId` 可为 null，所有账号仍须通过 Key 授权。提交只创建任务，不意味着上游已执行；HTTP 失败不自动重放提交。

## 更新与回退

先生成并测试新版本包，再通过宿主安装和切换。不要用不同内容覆盖已发布版本。停用插件可以停止任务并保留历史。回切前确认目标包仍支持宿主协议和四个状态命名空间。CPRS 3.70.0 无法加载使用 RPC v7 的 v0.6.1。没有兼容旧包时保留原实例并停用，改用经过验证的修复包。

升级检测库时同时更新算法、模型列表、挑战、校准与固定金样，并在历史中记录新检测器哈希。不能只添加模型名称或把另一项目的模型库套进现有算法。

## v0.7.0 通信协议与离线评分

- CPRS 3.70.0 只接受 RPC v9。沿用清单 v2、管理 v2 和维护 v1，使用 SDK 的 `PluginSession` 处理握手、帧、取消和流控。管理预算 120 秒，维护预算 7,200 秒。管理目录经宿主的 `dispatch_http` 分页读取，逐段接收，单页累计上限为 1 MiB。
- 固定 [Dubias faad7e4](https://github.com/Ikaleio/dubias/tree/faad7e4c3a79715b81864e075ca0a0aa17c3681a) 的 Rust 重排算法和同提交数据。按旧库顺序保存 `model-ids-83.json`。从新 `unified_bank.json` 提取 `built_at` 和原序五字段，核验 90 个身份、4,357 条回答和 1,429 组重排参考。旧记录仍按原摘要解释覆盖情况。
- 保留 36 题和原序列判定。完整三题使用重排 v2，前四候选各自的参考组总权重相同，查询不参与标准化。20 块特征包含间隔 2–5 的转移、三元组和步长转向。应用新库自带的判别截距，仅用 `calibration.transition_tau` 对修正后的全部 90 项分数归一化。部分有效只给初排，异常序列无排名。旧记录不重新评分。
- 从固定的干净检出执行 `node scripts/refresh-golden.mjs /path/to/dubias`。脚本核对提交、库与校准绑定，调用共享 TypeScript 入口及其内置 WebAssembly 生成金样。诊断保留原始解析个数，只有要求长度内的前缀进入评分。生产程序直接使用原生 Rust。用 `cargo test --manifest-path backend/Cargo.toml --locked --test detector` 验证。

## v0.6.1 巡检异常和恢复

每个计划按账号保存最近的明确结果。降智写入 `degraded`，路由移除该账号的基线，一致写入 `consistent`。仅降智后的首次一致记录 `recovered=true` 和 `recoveredFrom=degraded`，使恢复通知在前序证据超出 20 轮后仍可重试。疑似灰测、样本不足和普通失败保留基线。更换执行 Key、模型或思考强度时清空基线。

初始化时，即使已有 `outcomeRuleVersion`，也要按同计划、同账号、同模型和同档位的当轮门槛核实旧 `mismatch`。仅保留最后明确为降智的异常，清除旧路由及依据不足的标记。已清空的基线不会从历史重建。旧恢复行没有来源字段时也要核实，证据已过期时可能少一次恢复提醒。

初始化待发消息、发送、自动和手动重试以及 `canRetry` 共用筛选规则。路由和仅由路由引起的恢复不进入摘要，空摘要改为 `not_needed`。保留中断提醒、既有判定及已投递结果。回切 v0.6.0 后新轮次重新遵循旧通知规则。

## v0.6.0 多档参考与前四重排（历史版本）

固定使用 [Dubias 99c77bc](https://github.com/Ikaleio/dubias/tree/99c77bca4a9e07c9d17b9f3e44fd0c274e3356b7)。保留原有初排和 36 道挑战。重排模块移植自该提交的 `sdk/rust/src/rerank`，与初排共用 `features::positional_features`。Rust 直接读取内嵌的参考三元组，每个线程只缓存参考特征。上游 WebAssembly 仅用于生成 TypeScript 对照结果。

1. 先按原库顺序保存 `model-ids-84.json`，并在 `coverage_at` 登记旧检测器摘要。新库照旧提取 `built_at` 和模型的五个元数据字段，固定 83 个候选、3,925 条回答及 1,285 组重排参考。来源、全文件摘要和校准摘要见 `backend/data/provenance.json`。
2. 有效回答仍需满足至少 80 个整数和题目要求的 55%。序列检查比较各项中位数。只有一阶自相关大于 −0.23、相邻小步占比大于 5%、间隔一至三位的近邻数对占比大于 8% 同时成立时，才返回 `not_model`。
3. 普通部分回答只做初排。三份有效回答通过检查后，按稳定排序取前四名，依次加上重排内核返回的修正量，其他分数不变。使用 `calibration.rerank_tau` 对全部候选做温度 softmax。请求型号和推理档位不参与修正。门槛继续用规则 3，无历史重算和状态迁移。
4. 使用 Node 24 执行 `node scripts/refresh-golden.mjs /path/to/dubias`。先核对提交、库文件、参考摘要和校准绑定。保留原 18 组输入，加入 2 组 1214、6 组 xhigh / max 和 3 组序列边界。用 `cargo test --manifest-path backend/Cargo.toml --locked --test detector` 逐项验证。

## v0.5.6 全局认定门槛

新检测和巡检使用规则 3。三份回答有效且通过序列检查后，最高候选的原始校准概率达到 80% 即认定，所有模型共用同一门槛。低于门槛或检测器返回 `not_model` 时仍区分两类疑似灰测原因。前端在门槛附近显示更多小数位。

账号最近 40 次的摘要与详情按现行规则解释原有概率，读取时不写回。历史巡检保留当轮结论，通知重试和恢复沿用当轮规则。规则 1 使用 85%，规则 2 使用 95%，无版本轮次保留原有兼容处理。离线检测器、模型清单和校准与 v0.5.5 相同。

## v0.5.4 离线库与对照样例

固定使用 [LM Detector dbd87fd](https://github.com/Ikaleio/lm-detector/tree/dbd87fdc57e20a7f4409e54f24009154968ee680) 的 84 个候选和 3,601 条参考回答。沿用 v0.3.1 的模型字段提取方式和固定挑战。替换检测器前，按原顺序将旧库的 ID 写入 `model-ids-82.json`，在 `coverage_at` 里用旧检测器的 SHA-256 查找。新记录直接保存当次收录标记。模型门槛仍为规则 2，切换参考库不触发历史重新评分或状态迁移。

沿用原有 12 组输入，新增 GPT-6.3 Astra、GPT-6.2 Astra、Muse Ember 1.1 各两组。按上游 `holdout/report/latest.json` 的组内顺序，以样本 ID 和 `selected_attempt` 从 `holdout/samples.jsonl` 取出已接受回答，校验 `text_sha256` 后只保留 `text` 和 `expected_count`。更新 `provenance.json` 后用 Node.js 24 执行 `node scripts/refresh-golden.mjs /path/to/lm-detector`，再用 Rust 测试逐项核对。

## v0.5.0 离线库、判定和通知

82 模型库固定于 `aa45af3b51486be84e43c47a9c1dda806a1caf36`，校准绑定、金样数值及候选顺序与固定提交一起核验。评分先按每题要求截取数字，记录实际解析数。旧 64、75 模型覆盖信息按记录中的检测器摘要解释。

`GET api/snapshot` 和 `POST api/record` 都返回顶层 `verdict`。新记录带 `rule_version`，旧记录缺省。疑似灰测结果的 `assessment.reason` 为 `below_threshold` 或 `not_model`。原始归因仍保留在 `attribution`。巡检轮次使用 `ruleVersion`，条目保存实际判定、认定模型、原因、概率及有效份数。页面使用后端判定，不从候选排名重新推断结论。

v0.5.2 的 history schema v2 将 records 数组上限扩至 40，插件迁移时逐键保留 v1 原值。前端在最近 40 条中计算通过率和疑似灰测率，两项共用有效分母。疑似灰测数为 routed 和 gray 的合计。`consistent`、`routed` 和 `gray` 计为通过，`degraded` 仅计入分母。旧版 `consistent` 和 `mismatch` 按当时的通过和未通过计入。其他状态不参与计算。

`POST api/telegram/test` 只读检查 Bot 及目标聊天。轮次的 `canRetry` 控制手动重试入口。重试的正文沿用与发送相同的资格筛选。该版本通知包括降智、路由、中断和恢复一致。v0.6.1 起路由静默。

## v0.3.1 参考库与历史兼容

参考库固定于 `70159b7536a2ceb55c478c8c9472da81d3627e59`。从同一提交的 unified_bank.json 提取 built_at 及按顺序排列的 id、display_name、family、family_name、response_count；一并使用其 shared_detector.bin 与匹配的校准。历史 64 模型标识与旧二进制摘要绑定。

使用 Node 24 运行 `node scripts/refresh-golden.mjs /path/to/lm-detector`，上游检出必须位于 provenance.json 记录的提交。九组公开输入包括沿用的六组 CPA 样例、partial-issue-40 及上游 GPT-6.2 Sol/Astra 各自 query-01 至 query-03 的首份已接受回答。预期值由独立 TypeScript 算法计算；比较完整候选顺序、分数、概率、序列判断和诊断字段，误差上限 1e-9。

新检测记录中 reference_covered 和新轮次摘要中 referenceCovered 都表示当时的请求模型覆盖情况。旧详情及索引按已知 detector_revision 解释，未知版本省略该字段。查看历史不写回重新评分的结果。巡检沿用原有完整结果比较和恢复基线，库外提示随通知发送。

## v0.2.0 巡检与通知

`inspection`以宿主私有inspections/catalog保存最多20计划，rounds保存每计划最近20轮摘要，使用版本写入和进程内互斥。轮次及下一触发时间先落盘，再把使用确定性record ID的账号任务入队；重启把未完成轮次标记中断，不恢复模型队列。下一次时间按保存的锚点向前跨越全部错过周期，避免补跑。维护阶段和管理员操作共用同一状态机。

每轮通过key_facts获取非空显式分组，遍历完整账号facts分页，再用check_access取授权账号并去重；不直接查询宿主数据库。队列内每个挑战复核Key启用/分组绑定，实际模型请求继续走宿主执行/额度/计费。对话期间修改Key绑定使本轮剩余挑战失败，下一轮动态跟随新绑定。这里只保证每轮权限快照和宿主请求准入，不声称多次查询构成数据库事务。

Telegram配置由宿主握手注入；secretFields仅为telegramBotToken，telegramProxyUrl按用户要求作为普通配置。独立reqwest客户端显式直连或指定代理，关闭环境代理、重定向及底层自动重试，TLS正常验证；不打印Reqwest原始错误。Host HTTP合同无独立proxy参数，因此这里使用trustedProcess允许的独立客户端。取消父调用时终止通知未来；发送前落盘sending，跨调用/重启遗留sending转为unknown，需人工核对后重试。确认可重试错误最多3次，每次维护最多3条通知。

新增管理接口：GET api/inspection；POST api/inspection/save、api/inspection/action、api/inspection/key、api/telegram/test。保存/操作携带expectedVersion用于多页冲突检查。action为enable/pause/run/stop/delete/retry，retry额外携带roundId。新计划保存为暂停；“run”复用定时路径准备/提交，但不修改定时间隔。

历史Record增加可选inspection字段，旧数据缺省为None，不修改原两命名空间schema。**回退限制**：新inspections/rounds有数据后，宿主拒绝降级到未声明它们的0.1.0。优先停用插件并保全状态；需手动功能时使用声明相同命名空间的修复包。直接降级须另行导出/审核清理新命名空间，不删除原历史，不恢复旧库覆盖其他业务数据。安装后尚未创建新状态时可以切回原包。


## v0.3.1 手动选择

`GET api/snapshot` 返回 `manualPreferences`，含 `choices` 和 `version`。首次读取四项默认值，版本为 null。显式选择通过 `POST api/manual-preferences` 提交 `{ choices, expectedVersion }`。私有状态键 `inspections/manual-preferences` 独立于计划目录，仅保存分组 ID、执行 Key ID、请求模型与 1–3 的并发数。保存时核验新选分组和 Key，宿主按精确版本写入。重复提交相同值不增长版本，过期的不同值返回 409。

浏览器先取目录和偏好，再按 Key 读取模型。用户切换 Key 时废弃旧请求的结果；读取失败仍保留已保存的模型。对失效的分组无可执行的批量账号范围，明确重选后恢复操作。多标签页的过期写入需重新读取后选择。账号勾选与巡检设置有各自的生命周期。


## 检测请求的思考强度

手动提交和巡检计划接受可选的 `reasoningEffort`。缺省或 null 让模型使用默认强度，五个显式值为 low、medium、high、xhigh 和 max。每条任务和轮次保存其请求值，详情沿用原记录的蛇形字段名 `reasoning_effort`。默认请求保留 `reasoning.context`，显式请求在同一对象加入 `effort`。

手动页从 `api/snapshot` 读取 `manualReasoningEffort`。变更仅调用 `POST api/manual-reasoning-effort`，提交 `{choice: {reasoningEffort}, expectedVersion}`。该值保存在实例私有键 `inspections/manual-reasoning-effort`，独立于旧版严格读取的四项手动偏好。回退后旧版会忽略新档位，回退前请暂停采用显式强度的计划并记下设置。

## v0.5.3 模型认定门槛

新检测及巡检使用规则 2，门槛为 95%。账号摘要和详情接口按当次保留的归因和当前规则返回 assessment、rule_version 和 verdict。读取历史不会写回宿主状态。巡检轮次独立保存原始判定，待发送和重试通知按轮次版本使用当时的门槛。

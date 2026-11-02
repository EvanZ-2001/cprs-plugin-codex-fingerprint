# 开发、接口与维护

## 构建

准备 Rust 1.99.1、Node.js 24、pnpm 12.6.0。Rust SDK 和前端依赖由锁文件固定，独立构建不需要修改宿主源码。

```sh
pnpm --dir frontend install --frozen-lockfile
pnpm --dir frontend lint
pnpm --dir frontend build
cargo fmt --manifest-path backend/Cargo.toml --check
cargo clippy --manifest-path backend/Cargo.toml --all-targets --locked -- -D warnings
cargo test --manifest-path backend/Cargo.toml --locked
cargo install --locked --git https://github.com/zyycn/codex-proxy-rs.git \
  --rev 7a32c6cec206939d6ecf97ea5d29fc1fdbeec3cf codex-proxy-plugin-cli --root .tools
PLUGIN_CLI="$PWD/.tools/bin/cpr-plugin" bash scripts/package
```

输出在 `dist/`。资源受限时设置 `CARGO_BUILD_JOBS=1`。Linux 发布包要求 glibc 2.34 或更新；运行平台与包清单必须匹配。

`pnpm --dir frontend dev` 提供有明确标记的模拟预览，不调用真实账号。`?theme=dark` 切换模拟深色主题。生产页面使用宿主桥与主题，构建产物不包含模拟数据。

## 实现边界

- `detector`：固定算法、成套参数校验与模型别名归一；金样比较误差上限 1e-9
- `context` / `model`：完整上下文与指定账号的受管模型流，保留取消、超时和有限重试
- `jobs`：手动队列、全局六并发及每账号互斥
- `storage`：宿主私有状态，索引与 gzip 压缩详情分开，精确版本写入；每账号最多二十次
- `api`：管理页面接口与只读账号/分组目录，清空有范围校验

清单声明 `management` 与 `maintenance`，无请求中间件、调度策略或账号修改能力处理器。`maintenance` 只为手动队列提供有效的宿主回调生命周期，不创建定时检测或自有账号资源。没有任务时不请求模型。

状态每个命名空间受宿主 16 MiB 总量、每值 256 KiB 限制；达到容量时显式报错，不静默截断详情。账号删除后其历史仍在宿主实例私有数据中，页面只显示现有账号；删除插件实例会删除其全部私有数据，停用会保留。

后台请求使用选定 Client Key 的预算和账号范围；插件不保存管理员密码、Client Key 原文、OAuth Token 或代理凭据。请求失败信息不复制原始上游正文，以免账号材料进入历史。

## 管理接口

以下为 `window.codexProxyPlugin.request` 使用的相对路径，只能通过已登录的宿主管理桥访问：

| 方法 / 路径 | 输入 / 用途 |
| --- | --- |
| `GET api/snapshot` | 账号、分组、非秘密 Key 目录、任务进度及历史摘要 |
| `POST api/models` | `{clientKeyId}`，该 Key 可见模型 |
| `POST api/run` | `{accountIds, groupId, clientKeyId, model, concurrency}`，1–200 个不同账号，concurrency 为 1–3 |
| `POST api/cancel` | `{accountIds}`，停止队列与执行中的检测 |
| `POST api/record` | `{accountId, id}`，完整检测详情 |
| `POST api/clear` | `{accountIds}`，清空指定账号历史 |

成功直接返回业务 JSON；错误为 `{error: {code, message}}`。`groupId` 可为 null，所有账号仍须通过 Key 授权。提交只创建任务，不意味着上游已执行；HTTP 失败不自动重放提交。

## 更新与回退

先生成并测试新版本包，再通过宿主安装和切换。不要用不同内容覆盖已发布版本。停用插件可以停止任务并保留历史；需要回退时使用宿主版本切换，不恢复整库覆盖其他业务数据。

升级检测库时同时更新算法、模型列表、挑战、校准与固定金样，并在历史中记录新检测器哈希。不能只添加模型名称或把另一项目的模型库套进现有算法。

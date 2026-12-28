# 开源来源与固定版本

本项目原创部分 Copyright (c) 2026 EvanZ-2001，MIT 许可。

| 来源 | 固定提交 / 版本 | 使用范围 | 许可证 |
| --- | --- | --- | --- |
| haowang02/cpa-plugin-codex-candy-eval | `179d6dae48a0f0a735637ea2f373345b91caaca8` | 指纹流程与等价规则、完整上下文、早期金样的输入及旧版 64 模型标识 | [MIT](LICENSES/cpa-plugin-MIT.txt) |
| [Ikaleio/dubias](https://github.com/Ikaleio/dubias/tree/faad7e4c3a79715b81864e075ca0a0aa17c3681a) | `faad7e4c3a79715b81864e075ca0a0aa17c3681a` | Rust 评分与重排、挑战、90 模型参考与校准数据、序列判定、公开评估样例与 TypeScript 对照结果 | [MIT](LICENSES/lm-detector-MIT.txt) |
| Ikaleio/dubias | `99c77bca4a9e07c9d17b9f3e44fd0c274e3356b7` | 历史 83 模型标识及既有公开测试输入 | [MIT](LICENSES/lm-detector-MIT.txt) |
| Ikaleio/lm-detector | `dbd87fdc57e20a7f4409e54f24009154968ee680` | 初排数学核心、历史 84 模型标识及既有公开测试输入 | [MIT](LICENSES/lm-detector-MIT.txt) |
| Ikaleio/lm-detector | `aa45af3b51486be84e43c47a9c1dda806a1caf36` | 用于解释历史记录的 82 模型标识和既有公开测试输入 | [MIT](LICENSES/lm-detector-MIT.txt) |
| Ikaleio/lm-detector | `70159b7536a2ceb55c478c8c9472da81d3627e59` | 用于解释历史记录的 75 模型标识 | [MIT](LICENSES/lm-detector-MIT.txt) |
| zyycn/codex-proxy-rs | `e110812fe1b6726459ce709ec11e7cb4f59c9643` | 公开 Rust SDK 与官方打包器依赖 | Apache-2.0 |
| zyycn/codex-proxy-plugins | `f8c34b0912229e0b692cd042e9c053b3cb26c8d4` | 构建配置、SDK 测试会话辅助、管理页接入参考 | [Apache-2.0](LICENSES/codex-proxy-plugins-Apache-2.0.txt) |
| zyycn/codex-proxy-ui | v0.8.0，锁文件固定提交 | 前端组件与主题 | Apache-2.0 |
| xqy2006/ModelTrace | `6cd4a8ff0f3f4e49d6d6969dd2fbadfa1569fde2` | 方法参考，未混用其 18 模型库或校准参数 | MIT |

高思考强度对照输入来自 [Dubias 公开评估归档](https://github.com/Ikaleio/dubias-collections/releases/tag/gpt-astra-sol-openrouter-openai-xhigh-max-20261217)。数据哈希见 [provenance.json](backend/data/provenance.json)。本插件完全离线评分，不把样本上传到检测器网站。

当前参考库将 gpt-6-astra 与 gpt-6.1-sol 合为一个候选。该库的合并不代表本项目对两种服务身份作出独立确认。

# v0.7.0 · CPRS 3.70.0 和新版 Dubias 指纹库

- 支持 RPC v9，恢复升级 CPRS 3.70.0 后的指纹页面与后台巡检。请安装兼容包并在原实例切换版本。RPC v7 宿主请继续使用 v0.6.1。
- 新增 Gemini Helium、Claude Opus 5.6、Claude Sonnet 5.6、Mistral 5 Flash、Mistral 5 Nano、Kimi K3.2 Flash 和 HY4.1 Flash，共 90 个候选、4,357 条参考回答。
- 完整三题采用均衡参考权重、序列转移重排和配套校准。原有模型的排名、概率也可能改变。保留全局 80% 门槛，历史不重新评分。
- 巡检、通知、别名和手动偏好沿用原设置。没有兼容旧包时停用并保留配置，删除实例会丢失私有历史。

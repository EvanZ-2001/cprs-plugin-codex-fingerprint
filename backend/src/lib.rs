//! Codex 指纹插件的业务模块与宿主组合入口
pub mod api;
pub mod context;
pub mod detector;
pub mod host;
pub mod inspection;
pub mod jobs;
pub mod model;
pub mod storage;
pub mod telegram;

use gateway_plugin_sdk::{
    ErrorCode, Manifest, PluginFault,
    call::host::{StateMigrationChange, StateMigrationResult},
    client::{ComposedPlugin, Empty, PluginBuilder, TypedReply, methods},
};
use std::sync::Arc;
pub const PLUGIN_ID: &str = "evanz-2001.codex-fingerprint";
pub fn manifest() -> Result<Manifest, gateway_plugin_sdk::ManifestError> {
    Manifest::from_author_slice(include_bytes!("../../plugin.json"))
}
pub fn plugin() -> Result<ComposedPlugin, gateway_plugin_sdk::client::AuthorError> {
    plugin_with_configuration(serde_json::json!({}))
}
pub fn plugin_with_configuration(
    configuration: serde_json::Value,
) -> Result<ComposedPlugin, gateway_plugin_sdk::client::AuthorError> {
    let jobs = Arc::new(jobs::Jobs::default());
    let inspector = Arc::new(inspection::Inspector::new(configuration));
    let management_inspector = inspector.clone();
    let management = jobs.clone();
    let worker = jobs;
    PluginBuilder::from_json(include_bytes!("../../plugin.json"))?
        .on(methods::STATE_MIGRATE, |call| async move {
            let request = call.request;
            if request.namespace != "history"
                || (request.from_schema_version, request.to_schema_version) != (1, 2)
            {
                return Err(PluginFault::new(
                    ErrorCode::Rejected,
                    "不支持的历史迁移版本",
                ));
            }
            // v2 只扩大数组长度上限，宿主会按新 schema 校验保留的原值。
            let changes = request
                .records
                .into_iter()
                .map(|record| StateMigrationChange::Keep { key: record.key })
                .collect();
            Ok(TypedReply::new(StateMigrationResult { changes }))
        })?
        .management(api::registration(), move |call| {
            let jobs = management.clone();
            let inspector = management_inspector.clone();
            async move { api::handle(jobs, inspector, call).await }
        })?
        .on(methods::RECONCILE, move |call| {
            let jobs = worker.clone();
            let inspector = inspector.clone();
            async move {
                let before = tokio::select! {
                    _ = call.cancellation.cancelled() => return Ok(TypedReply::new(Empty {})),
                    result = inspector.tick(&call.host, &jobs, true) => result,
                };
                if let Err(e) = before {
                    *jobs.storage_error.lock().await =
                        Some("巡检状态读写失败，请检查宿主存储或计划配置".into());
                    return Err(e);
                }
                jobs.run(call.host.clone(), call.cancellation.clone())
                    .await?;
                tokio::select! {
                    _ = call.cancellation.cancelled() => {},
                    result = inspector.tick(&call.host, &jobs, false) => { result?; },
                }
                Ok(TypedReply::new(Empty {}))
            }
        })?
        .build()
}

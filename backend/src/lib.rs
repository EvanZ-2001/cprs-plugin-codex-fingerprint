//! Codex 指纹插件的业务模块与宿主组合入口
pub mod api;
pub mod context;
pub mod detector;
pub mod host;
pub mod jobs;
pub mod model;
pub mod storage;

use gateway_plugin_sdk::{
    Manifest,
    client::{ComposedPlugin, Empty, PluginBuilder, TypedReply, methods},
};
use std::sync::Arc;
pub const PLUGIN_ID: &str = "evanz-2001.codex-fingerprint";
pub fn manifest() -> Result<Manifest, gateway_plugin_sdk::ManifestError> {
    Manifest::from_author_slice(include_bytes!("../../plugin.json"))
}
pub fn plugin() -> Result<ComposedPlugin, gateway_plugin_sdk::client::AuthorError> {
    let jobs = Arc::new(jobs::Jobs::default());
    let management = jobs.clone();
    let worker = jobs;
    PluginBuilder::from_json(include_bytes!("../../plugin.json"))?
        .management(api::registration(), move |call| {
            let jobs = management.clone();
            async move { api::handle(jobs, call).await }
        })?
        .on(methods::RECONCILE, move |call| {
            let jobs = worker.clone();
            async move {
                jobs.run(call.host, call.cancellation).await?;
                Ok(TypedReply::new(Empty {}))
            }
        })?
        .build()
}

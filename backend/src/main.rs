//! 插件进程入口，仅在管理员提交任务后调用模型
use gateway_plugin_sdk::{
    CallBudgets, Stage,
    client::{PluginSession, SessionConfig},
};

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut session = PluginSession::accept(
        tokio::io::stdin(),
        tokio::io::stdout(),
        SessionConfig::default(),
    )
    .await?;
    session.set_call_budgets(CallBudgets::from([
        (Stage::Management, 120000),
        (Stage::Maintenance, 7200000),
    ]))?;
    let plugin = cprs_plugin_codex_fingerprint::plugin()?;
    session.run(plugin).await?;
    Ok(())
}

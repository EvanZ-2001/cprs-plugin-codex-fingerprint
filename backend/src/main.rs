//! 插件进程入口，配置来自宿主握手；启用的巡检由维护调用驱动。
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
    let plugin = cprs_plugin_codex_fingerprint::plugin_with_configuration(
        session.handshake().configuration.clone(),
    )?;
    session.run(plugin).await?;
    Ok(())
}

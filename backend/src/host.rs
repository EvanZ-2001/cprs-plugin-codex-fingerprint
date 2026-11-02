//! 公开宿主回调的编解码与只读账号目录
use gateway_plugin_sdk::{
    ErrorCode, PluginFault,
    call::host::{ClientKey, KeyListRequest, KeyListResult},
    client::HostClient,
};
use serde::{Serialize, de::DeserializeOwned};

pub async fn metadata<I: Serialize, O: DeserializeOwned>(
    host: &HostClient,
    method: &str,
    input: &I,
    payload: Vec<u8>,
) -> Result<(O, Vec<u8>), PluginFault> {
    let reply = host
        .call(
            method,
            serde_json::to_value(input).map_err(|_| invalid())?,
            payload,
        )
        .await
        .map_err(|e| e.into_plugin_fault())?;
    Ok((
        serde_json::from_value(reply.result).map_err(|_| invalid())?,
        reply.payload,
    ))
}

pub fn invalid() -> PluginFault {
    PluginFault::new(ErrorCode::Fault, "宿主返回了无效数据")
}

pub async fn keys(host: &HostClient) -> Result<Vec<ClientKey>, PluginFault> {
    let mut items = Vec::new();
    let mut cursor = None;
    loop {
        let (page, _): (KeyListResult, _) = metadata(
            host,
            "host.keys.list",
            &KeyListRequest {
                cursor: cursor.clone(),
                limit: 200,
            },
            Vec::new(),
        )
        .await?;
        items.extend(page.keys);
        if page.next_cursor.is_none() {
            return Ok(items);
        }
        if cursor == page.next_cursor || items.len() > 10000 {
            return Err(invalid());
        }
        cursor = page.next_cursor;
    }
}

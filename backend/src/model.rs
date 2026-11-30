//! 指定账号的受管模型请求、三分钟期限与有限重试
use crate::{
    context, detector, host,
    storage::{Sample, Usage},
};
use gateway_plugin_sdk::{
    ErrorCode, PluginFault,
    call::{
        host::{
            ModelEventBatch, ModelExecuteRequest, ModelOperation, ModelStreamCloseRequest,
            ModelStreamReadRequest, ModelStreamReadResult, ModelStreamResult,
        },
        model::{CanonicalEvent, FinishReason},
    },
    client::HostClient,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::time::Duration;
use tokio_util::sync::CancellationToken;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ReasoningEffort {
    Low,
    Medium,
    High,
    Xhigh,
    Max,
}

pub fn retryable(fault: &PluginFault) -> bool {
    if matches!(fault.http_status, Some(401 | 403 | 429)) {
        return false;
    }
    fault.code == ErrorCode::Timeout
        || fault.http_status.is_some_and(|s| s == 408 || s >= 500)
        || (fault.http_status.is_none() && fault.code == ErrorCode::Upstream)
}

fn safe_error(fault: &PluginFault) -> String {
    if let Some(status) = fault.http_status {
        return format!("宿主模型请求失败（HTTP {status}）");
    }
    match fault.code {
        ErrorCode::Cancelled => "检测已取消",
        ErrorCode::Timeout => "模型 3 分钟内未完成回答",
        ErrorCode::PermissionDenied | ErrorCode::Rejected => {
            "账号或模型不在所选 Key 的可用范围内，或当前请求被拒绝"
        }
        ErrorCode::Capacity => "宿主当前并发容量不足",
        _ => "宿主模型请求未完成",
    }
    .into()
}

pub async fn collect(
    host: &HostClient,
    account: &str,
    key: &str,
    model: &str,
    effort: Option<ReasoningEffort>,
    mut sample: Sample,
    cancel: &CancellationToken,
) -> Sample {
    let body = serde_json::to_vec(&context::request(
        account,
        model,
        effort,
        &sample.instructions,
        &sample.prompt,
    ))
    .unwrap();
    for attempt in 1..=3 {
        if cancel.is_cancelled() {
            sample.error = Some("检测已取消".into());
            break;
        }
        sample.attempts = attempt;
        let mut usage = Usage::default();
        let mut text = String::new();
        let mut stream = None;
        let mut request_id = None;
        let result = tokio::select! {
            _=cancel.cancelled()=>Err(PluginFault::new(ErrorCode::Cancelled,"取消")),
            result=tokio::time::timeout(Duration::from_secs(180),execute(host,account,key,model,&body,&mut stream,&mut request_id,&mut usage,&mut text))=>result.unwrap_or_else(|_|Err(PluginFault::new(ErrorCode::Timeout,"超时"))),
        };
        // 关闭由本次父调用创建的流，先释放上游请求再考虑下一次尝试
        if let Some(stream) = stream {
            let _: Result<(Value, _), _> = host::metadata(
                host,
                "host.model.stream_close",
                &ModelStreamCloseRequest { stream },
                Vec::new(),
            )
            .await;
        }
        if let Some(id) = request_id {
            sample.request_ids.push(id);
        }
        sample.usage.add(&usage);
        sample.text = text;
        sample.parsed_numbers = detector::parse_numbers(&sample.text)
            .len()
            .min(sample.expected_count as usize);
        let retry = match result {
            Ok(()) => match detector::validate_text(&sample.text, sample.expected_count) {
                Ok((text, parsed)) => {
                    sample.text = text;
                    sample.parsed_numbers = parsed;
                    sample.accepted = true;
                    sample.error = None;
                    break;
                }
                Err(error) => {
                    sample.error = Some(error.into());
                    true
                }
            },
            Err(fault) => {
                sample.error = Some(safe_error(&fault));
                retryable(&fault)
            }
        };
        if !retry || attempt == 3 {
            break;
        }
        tokio::select! {_=cancel.cancelled()=>break,_=tokio::time::sleep(Duration::from_secs(1<<attempt))=>{}}
    }
    sample
}

#[allow(clippy::too_many_arguments)]
async fn execute(
    host: &HostClient,
    account: &str,
    key: &str,
    model: &str,
    body: &[u8],
    stream: &mut Option<String>,
    request_id: &mut Option<String>,
    usage: &mut Usage,
    text: &mut String,
) -> Result<(), PluginFault> {
    let request = ModelExecuteRequest {
        client_key_id: Some(key.into()),
        model: model.into(),
        protocol: "openai".into(),
        operation: ModelOperation::Generate,
        provider: Some("openai".into()),
        account_id: Some(account.into()),
        previous_response_id: None,
    };
    let (started, _): (ModelStreamResult, _) =
        host::metadata(host, "host.model.execute_stream", &request, body.to_vec()).await?;
    *request_id = Some(started.request_id);
    *stream = Some(started.stream.clone());
    let mut completed = false;
    loop {
        let (result, payload): (ModelStreamReadResult, _) = host::metadata(
            host,
            "host.model.stream_read",
            &ModelStreamReadRequest {
                stream: started.stream.clone(),
                maximum_bytes: 1024 * 1024,
            },
            Vec::new(),
        )
        .await?;
        if !payload.is_empty() {
            let batch = ModelEventBatch::decode(&payload).map_err(|_| host::invalid())?;
            for event in batch.events {
                for fact in event.facts {
                    match fact {
                        CanonicalEvent::TextDelta { text: delta, .. } => {
                            if text.len() + delta.len() > 64000 {
                                return Err(PluginFault::new(ErrorCode::Upstream, "回答过长"));
                            }
                            text.push_str(&delta);
                        }
                        CanonicalEvent::Usage { usage: u } => {
                            *usage = Usage {
                                input_tokens: u.input_tokens,
                                output_tokens: u.output_tokens,
                                reasoning_tokens: u.reasoning_tokens,
                            };
                        }
                        CanonicalEvent::Completed { reason, .. } => {
                            completed = matches!(reason, FinishReason::Stop);
                        }
                        _ => {}
                    }
                }
            }
        }
        if result.end {
            break;
        }
    }
    if !completed || text.trim().is_empty() {
        return Err(PluginFault::new(ErrorCode::Upstream, "模型未返回完整文本"));
    }
    Ok(())
}

//! 每账号最近二十次检测记录与版本校验持久化
use crate::{detector::Attribution, host, model::ReasoningEffort};
use base64::Engine;
use gateway_plugin_sdk::{
    ErrorCode, PluginFault,
    call::host::{StateGetRequest, StateGetResult, StatePutRequest, StatePutResult},
    client::HostClient,
};
use serde::{Deserialize, Serialize};
use std::io::{Read, Write};

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Usage {
    pub input_tokens: Option<u64>,
    pub output_tokens: Option<u64>,
    pub reasoning_tokens: Option<u64>,
}

impl Usage {
    pub fn add(&mut self, other: &Self) {
        fn sum(a: &mut Option<u64>, b: Option<u64>) {
            if let Some(b) = b {
                *a = Some(a.unwrap_or_default().saturating_add(b));
            }
        }
        sum(&mut self.input_tokens, other.input_tokens);
        sum(&mut self.output_tokens, other.output_tokens);
        sum(&mut self.reasoning_tokens, other.reasoning_tokens);
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Sample {
    pub instructions: String,
    pub prompt: String,
    pub expected_count: u64,
    pub attempts: u8,
    pub text: String,
    pub error: Option<String>,
    pub parsed_numbers: usize,
    pub accepted: bool,
    pub request_ids: Vec<String>,
    pub usage: Usage,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Record {
    pub id: String,
    pub model: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning_effort: Option<ReasoningEffort>,
    pub time: String,
    pub status: String,
    pub error: Option<String>,
    pub duration_ms: u64,
    pub concurrency: usize,
    pub detector_revision: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reference_covered: Option<bool>,
    pub samples: Vec<Sample>,
    pub attribution: Option<Attribution>,
    pub usage: Usage,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inspection: Option<InspectionOrigin>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct InspectionOrigin {
    pub plan_id: String,
    pub round_id: String,
    pub group_ids: Vec<String>,
}

pub async fn json_load<T: serde::de::DeserializeOwned + Default>(
    host: &HostClient,
    namespace: &str,
    key: &str,
) -> Result<(T, Option<u64>), PluginFault> {
    let (r, _): (StateGetResult, _) = host::metadata(
        host,
        "host.state.get",
        &StateGetRequest {
            namespace: namespace.into(),
            key: key.into(),
        },
        Vec::new(),
    )
    .await?;
    match r.record {
        Some(r) => Ok((
            serde_json::from_value(r.value).map_err(|_| host::invalid())?,
            Some(r.version),
        )),
        None => Ok((T::default(), None)),
    }
}

pub async fn json_put<T: Serialize>(
    host: &HostClient,
    namespace: &str,
    key: &str,
    value: &T,
    version: Option<u64>,
) -> Result<u64, PluginFault> {
    let value = serde_json::to_value(value).map_err(|_| host::invalid())?;
    if serde_json::to_vec(&value)
        .map_err(|_| host::invalid())?
        .len()
        > 250_000
    {
        return Err(PluginFault::new(
            ErrorCode::Capacity,
            "巡检状态达到存储上限",
        ));
    }
    let (r, _): (StatePutResult, _) = host::metadata(
        host,
        "host.state.put",
        &StatePutRequest {
            namespace: namespace.into(),
            key: key.into(),
            value,
            expected_version: version,
        },
        Vec::new(),
    )
    .await?;
    Ok(r.version)
}

pub async fn json_delete(host: &HostClient, namespace: &str, key: &str) -> Result<(), PluginFault> {
    let (_, v): (serde_json::Value, _) = json_load(host, namespace, key).await?;
    if let Some(expected_version) = v {
        let _: (gateway_plugin_sdk::call::host::StateDeleteResult, _) = host::metadata(
            host,
            "host.state.delete",
            &gateway_plugin_sdk::call::host::StateDeleteRequest {
                namespace: namespace.into(),
                key: key.into(),
                expected_version,
            },
            Vec::new(),
        )
        .await?;
    }
    Ok(())
}

impl Record {
    pub fn with_reference_coverage(mut self) -> Self {
        if self.reference_covered.is_none() {
            self.reference_covered =
                crate::detector::coverage_at(&self.detector_revision, &self.model);
        }
        self
    }

    pub fn summary(&self) -> Self {
        let mut r = self.clone();
        r.samples.clear();
        if let Some(a) = r.attribution.as_mut() {
            a.results.clear();
            a.diagnostics.clear();
        }
        r
    }
}

#[derive(Clone, Default, Serialize, Deserialize)]
pub struct History {
    pub records: Vec<Record>,
}

pub fn upsert(records: &mut Vec<Record>, record: Record) {
    if let Some(index) = records.iter().position(|r| r.id == record.id) {
        records[index] = record;
    } else {
        records.push(record);
    }
    if records.len() > 20 {
        records.drain(..records.len() - 20);
    }
}

pub async fn load(host: &HostClient, account: &str) -> Result<(History, Option<u64>), PluginFault> {
    let (result, _): (StateGetResult, _) = host::metadata(
        host,
        "host.state.get",
        &StateGetRequest {
            namespace: "history".into(),
            key: account.into(),
        },
        Vec::new(),
    )
    .await?;
    match result.record {
        Some(r) => Ok((
            serde_json::from_value(r.value).map_err(|_| host::invalid())?,
            Some(r.version),
        )),
        None => Ok((History::default(), None)),
    }
}

pub async fn update(
    host: &HostClient,
    account: &str,
    record: Option<&Record>,
) -> Result<(), PluginFault> {
    if let Some(record) = record {
        let key = format!("{account}/{}", record.id);
        let (old, _): (StateGetResult, _) = host::metadata(
            host,
            "host.state.get",
            &StateGetRequest {
                namespace: "records".into(),
                key: key.clone(),
            },
            Vec::new(),
        )
        .await?;
        let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        encoder
            .write_all(&serde_json::to_vec(record).map_err(|_| host::invalid())?)
            .map_err(|_| host::invalid())?;
        let data = base64::engine::general_purpose::STANDARD
            .encode(encoder.finish().map_err(|_| host::invalid())?);
        let _: (StatePutResult, _) = host::metadata(
            host,
            "host.state.put",
            &StatePutRequest {
                namespace: "records".into(),
                key,
                value: serde_json::json!({"encoding":"gzip-json-v1","data":data}),
                expected_version: old.record.map(|r| r.version),
            },
            Vec::new(),
        )
        .await?;
    }
    for _ in 0..3 {
        let (mut history, version) = load(host, account).await?;
        let previous = history.records.clone();
        if let Some(record) = record {
            upsert(&mut history.records, record.summary());
        } else {
            history.records.clear();
        }
        let removed: Vec<_> = previous
            .into_iter()
            .filter(|old| !history.records.iter().any(|r| r.id == old.id))
            .collect();
        let result: Result<(StatePutResult, Vec<u8>), _> = host::metadata(
            host,
            "host.state.put",
            &StatePutRequest {
                namespace: "history".into(),
                key: account.into(),
                value: serde_json::to_value(history).map_err(|_| host::invalid())?,
                expected_version: version,
            },
            Vec::new(),
        )
        .await;
        match result {
            Ok(_) => {
                for old in removed {
                    let key = format!("{account}/{}", old.id);
                    let (current, _): (StateGetResult, _) = host::metadata(
                        host,
                        "host.state.get",
                        &StateGetRequest {
                            namespace: "records".into(),
                            key: key.clone(),
                        },
                        Vec::new(),
                    )
                    .await?;
                    if let Some(current) = current.record {
                        let _: (gateway_plugin_sdk::call::host::StateDeleteResult, _) =
                            host::metadata(
                                host,
                                "host.state.delete",
                                &gateway_plugin_sdk::call::host::StateDeleteRequest {
                                    namespace: "records".into(),
                                    key,
                                    expected_version: current.version,
                                },
                                Vec::new(),
                            )
                            .await?;
                    }
                }
                return Ok(());
            }
            Err(e) if e.code == ErrorCode::Conflict => continue,
            Err(e) => return Err(e),
        }
    }
    Err(PluginFault::new(
        ErrorCode::Conflict,
        "记录已被其他操作更新",
    ))
}

pub async fn detail(host: &HostClient, account: &str, id: &str) -> Result<Record, PluginFault> {
    let (result, _): (StateGetResult, _) = host::metadata(
        host,
        "host.state.get",
        &StateGetRequest {
            namespace: "records".into(),
            key: format!("{account}/{id}"),
        },
        Vec::new(),
    )
    .await?;
    let record = result
        .record
        .ok_or_else(|| PluginFault::new(ErrorCode::InvalidInput, "记录不存在或已被清空"))?;
    if record.value["encoding"] != "gzip-json-v1" {
        return Err(host::invalid());
    }
    let compressed = base64::engine::general_purpose::STANDARD
        .decode(record.value["data"].as_str().ok_or_else(host::invalid)?)
        .map_err(|_| host::invalid())?;
    let mut bytes = Vec::new();
    flate2::read::GzDecoder::new(compressed.as_slice())
        .take(1048577)
        .read_to_end(&mut bytes)
        .map_err(|_| host::invalid())?;
    if bytes.len() > 1048576 {
        return Err(host::invalid());
    }
    serde_json::from_slice(&bytes).map_err(|_| host::invalid())
}

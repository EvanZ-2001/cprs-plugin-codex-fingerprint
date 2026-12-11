//! 每账号最近四十次检测记录与版本校验持久化
use crate::{
    detector::{self, Attribution},
    host,
    model::ReasoningEffort,
};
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

pub const RULE_VERSION: u8 = 1;
const MODEL_CONFIDENCE: f64 = 0.85;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Verdict {
    Consistent,
    Degraded,
    Routed,
    Gray,
}

impl Verdict {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Consistent => "consistent",
            Self::Degraded => "degraded",
            Self::Routed => "routed",
            Self::Gray => "gray",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GrayReason {
    NotModel,
    BelowThreshold,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Assessment {
    pub verdict: Verdict,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<GrayReason>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
}

impl Assessment {
    fn gray(reason: GrayReason) -> Self {
        Self {
            verdict: Verdict::Gray,
            reason: Some(reason),
            model: None,
        }
    }

    pub fn from_candidate(
        request: &str,
        candidate: &str,
        probability: Option<f64>,
    ) -> Option<Self> {
        let probability = probability.filter(|p| (0.0..=1.0).contains(p))?;
        if candidate.trim().is_empty() {
            return None;
        }
        if probability < MODEL_CONFIDENCE {
            return Some(Self::gray(GrayReason::BelowThreshold));
        }
        let id = detector::model_id(candidate);
        let verdict = if detector::equivalent(request, candidate) {
            Verdict::Consistent
        } else if matches!(id.as_str(), "gpt-5.6-luna" | "gpt-6-luna") {
            Verdict::Degraded
        } else {
            Verdict::Routed
        };
        Some(Self {
            verdict,
            reason: None,
            model: Some(id),
        })
    }

    pub fn from_record(record: &Record) -> Option<Self> {
        if !matches!(record.status.as_str(), "completed" | "partial") {
            return None;
        }
        let a = record.attribution.as_ref()?;
        if a.decision == "not_model" && (1..=3).contains(&a.used_outputs) {
            return Some(Self::gray(GrayReason::NotModel));
        }
        if record.status != "completed" || a.used_outputs != 3 {
            return None;
        }
        Self::from_candidate(&record.model, &a.prediction, a.probability)
    }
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
    pub rule_version: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub assessment: Option<Assessment>,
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
    // 旧包写回某账号的索引时会省略新增字段，82 模型库的摘要可恢复这代规则。
    fn repair_rule_metadata(&mut self) {
        if self.rule_version.is_none()
            && self.detector_revision
                == "sha256:46b98a0851359027e78ae621a21568a718e98ba5475140712630c48d85880b22"
        {
            self.rule_version = Some(RULE_VERSION);
            self.assessment = Assessment::from_record(self);
        }
    }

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

const HISTORY_LIMIT: usize = 40;

pub fn upsert(records: &mut Vec<Record>, record: Record) {
    if let Some(index) = records.iter().position(|r| r.id == record.id) {
        records[index] = record;
    } else {
        records.push(record);
    }
    if records.len() > HISTORY_LIMIT {
        records.drain(..records.len() - HISTORY_LIMIT);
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
        Some(r) => {
            let mut history: History =
                serde_json::from_value(r.value).map_err(|_| host::invalid())?;
            for record in &mut history.records {
                record.repair_rule_metadata();
            }
            Ok((history, Some(r.version)))
        }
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
    let mut record: Record = serde_json::from_slice(&bytes).map_err(|_| host::invalid())?;
    record.repair_rule_metadata();
    Ok(record)
}

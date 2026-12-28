//! 固定参考库的数字指纹归因及 CPA 兼容判定
mod codec;
mod features;
mod ranker;
mod rerank;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::sync::LazyLock;

pub use features::{minimum_numbers, parse_numbers};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Sequence {
    pub autocorrelation: f64,
    pub small_step_share: f64,
    pub model_like: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Output {
    pub text: String,
    pub expected_count: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Candidate {
    pub model: String,
    pub display_name: String,
    pub family: String,
    pub family_name: String,
    pub score: f64,
    pub probability: Option<f64>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Diagnostic {
    pub index: usize,
    pub parsed_numbers: usize,
    pub minimum_numbers: u64,
    pub accepted: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Attribution {
    pub decision: String,
    pub prediction: String,
    pub prediction_name: String,
    pub family_prediction_name: String,
    pub probability: Option<f64>,
    pub used_outputs: usize,
    pub sequence: Sequence,
    pub results: Vec<Candidate>,
    pub diagnostics: Vec<Diagnostic>,
}

struct Detector {
    models: serde_json::Value,
    ranker: ranker::Ranker,
    references: Vec<Vec<u32>>,
    transition_tau: f64,
}

static DETECTOR: LazyLock<Detector> = LazyLock::new(|| {
    let provenance: serde_json::Value =
        serde_json::from_slice(include_bytes!("../../data/provenance.json")).expect("来源记录损坏");
    assert_eq!(
        revision().strip_prefix("sha256:"),
        provenance["sha256"]["shared_detector.bin"].as_str()
    );
    let data =
        codec::decode(include_bytes!("../../data/shared_detector.bin")).expect("固定检测库损坏");
    let models: serde_json::Value =
        serde_json::from_slice(include_bytes!("../../data/models.json")).expect("固定模型库损坏");
    let header = &data.header;
    let entries = models["models"].as_array().expect("模型列表损坏");
    let ids: Vec<_> = entries.iter().map(|m| m["id"].clone()).collect();
    let calibration = &header["calibration"];
    assert_eq!(
        header["source_reference_sha256"],
        provenance["source_reference_sha256"]
    );
    assert_eq!(
        header["calibration_sha256"],
        provenance["calibration_sha256"]
    );
    assert_eq!(header["schema"], "shared-detector-v2");
    assert_eq!(header["base_sha256"], provenance["base_sha256"]);
    assert_eq!(header["bank_built_at"], models["built_at"]);
    assert_eq!(header["model_ids"], serde_json::json!(ids));
    assert_eq!(calibration["schema"], "shared-confidence-v2");
    assert_eq!(calibration["method"], "ranking-temperature");
    assert_eq!(calibration["binding"]["model_ids"], header["model_ids"]);
    assert_eq!(calibration["binding"]["base_sha256"], header["base_sha256"]);
    assert_eq!(
        calibration["binding"]["reference_sha256"],
        header["source_reference_sha256"]
    );
    let counts = data.vec(&header["response_counts"]).expect("样本计数损坏");
    assert_eq!(counts.len(), entries.len());
    assert!(
        entries
            .iter()
            .zip(counts)
            .all(|(m, n)| m["response_count"].as_f64() == Some(n))
    );
    let transition_tau = data
        .transition_tau()
        .expect("重排版本或序列转移校准参数错误");
    let references = data
        .rerank_references(entries.len())
        .expect("重排参考组损坏");
    Detector {
        ranker: data.ranker(entries.len()).expect("检测参数损坏"),
        models,
        references,
        transition_tau,
    }
});

const REVISION_64: &str = "sha256:9ac93e5e580f5bac887f97a20bfae15d0a3ad08c6372e4b3552fce6708078a80";
const REVISION_75: &str = "sha256:a55d4bb275b09b630d9deeeac5a119077869a40dc65132ffff0ab87e58b7c9e9";
const REVISION_82: &str = "sha256:46b98a0851359027e78ae621a21568a718e98ba5475140712630c48d85880b22";
const REVISION_83: &str = "sha256:a209ffa4f8b88620c884bbb3ae4494308b2a81d95996672f034413cb759ebf0f";
const REVISION_84: &str = "sha256:0dd5c242c23eeda1b936e200faaf665e54fca95e2787065127c005e6dd346236";
static IDS_64: LazyLock<Vec<String>> = LazyLock::new(|| {
    serde_json::from_slice(include_bytes!("../../data/model-ids-64.json")).expect("64 模型列表损坏")
});
static IDS_75: LazyLock<Vec<String>> = LazyLock::new(|| {
    serde_json::from_slice(include_bytes!("../../data/model-ids-75.json")).expect("75 模型列表损坏")
});
static IDS_82: LazyLock<Vec<String>> = LazyLock::new(|| {
    serde_json::from_slice(include_bytes!("../../data/model-ids-82.json")).expect("82 模型列表损坏")
});
static IDS_83: LazyLock<Vec<String>> = LazyLock::new(|| {
    serde_json::from_slice(include_bytes!("../../data/model-ids-83.json")).expect("83 模型列表损坏")
});
static IDS_84: LazyLock<Vec<String>> = LazyLock::new(|| {
    serde_json::from_slice(include_bytes!("../../data/model-ids-84.json")).expect("84 模型列表损坏")
});

static REVISION: LazyLock<String> = LazyLock::new(|| {
    format!(
        "sha256:{:x}",
        Sha256::digest(include_bytes!("../../data/shared_detector.bin"))
    )
});
pub fn revision() -> &'static str {
    &REVISION
}

pub fn covers(model: &str) -> bool {
    let id = model_id(model);
    DETECTOR.models["models"]
        .as_array()
        .expect("固定模型列表")
        .iter()
        .any(|m| m["id"].as_str() == Some(id.as_str()))
}

pub fn coverage_at(revision_id: &str, model: &str) -> Option<bool> {
    match revision_id {
        REVISION_64 => Some(IDS_64.contains(&model_id(model))),
        REVISION_75 => Some(IDS_75.contains(&model_id(model))),
        REVISION_82 => Some(IDS_82.contains(&model_id(model))),
        REVISION_83 => Some(IDS_83.contains(&model_id(model))),
        REVISION_84 => Some(IDS_84.contains(&model_id(model))),
        id if id == revision() => Some(covers(model)),
        _ => None,
    }
}

pub fn model_id(model: &str) -> String {
    let name = model
        .trim()
        .rsplit('/')
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase();
    match name.as_str() {
        "gpt-6.1-sol" => "gpt-6-astra".into(),
        "deepseek-flash" => "deepseek-v4.1-flash-1017".into(),
        _ => name,
    }
}

pub fn equivalent(left: &str, right: &str) -> bool {
    !left.trim().is_empty() && !right.trim().is_empty() && model_id(left) == model_id(right)
}

pub fn validate_text(answer: &str, expected: u64) -> Result<usize, &'static str> {
    if answer.len() > 64000 {
        return Err("回答过长");
    }
    let parsed = parse_numbers(answer).len();
    if (parsed as u64) < minimum_numbers(expected) {
        return Err("有效数字不足");
    }
    Ok(parsed)
}

pub fn analyze(outputs: &[Output]) -> Result<Attribution, &'static str> {
    let mut accepted = Vec::new();
    let diagnostics = outputs
        .iter()
        .enumerate()
        .map(|(index, o)| {
            let mut numbers = parse_numbers(&o.text);
            let minimum = minimum_numbers(o.expected_count);
            let valid = numbers.len() as u64 >= minimum;
            let diagnostic = Diagnostic {
                index,
                parsed_numbers: numbers.len(),
                minimum_numbers: minimum,
                accepted: valid,
            };
            if valid {
                // 金样诊断记录原长度，排名与建库时一样，只使用题目要求的前缀。
                if o.expected_count > 0 {
                    numbers.truncate(o.expected_count as usize);
                }
                accepted.push(numbers);
            }
            diagnostic
        })
        .collect();
    if accepted.is_empty() {
        return Err("未采集到有效数字序列");
    }
    let sequence = ranker::sequence_shape(&accepted);
    let mut result = Attribution {
        decision: String::new(),
        prediction: String::new(),
        prediction_name: String::new(),
        family_prediction_name: String::new(),
        probability: None,
        used_outputs: accepted.len(),
        sequence,
        results: Vec::new(),
        diagnostics,
    };
    if !result.sequence.model_like {
        result.decision = "not_model".into();
        return Ok(result);
    }
    let detector = &*DETECTOR;
    let mut scores = detector.ranker.rank(&accepted).ok_or("无法计算指纹排名")?;
    let probabilities = if accepted.len() == 3 {
        rerank::apply(&mut scores, &accepted, &detector.references).ok_or("无法重排指纹候选")?;
        Some(ranker::calibrate(&scores, detector.transition_tau))
    } else {
        result.decision = "partial".into();
        None
    };
    result.results = detector.models["models"]
        .as_array()
        .expect("固定模型列表")
        .iter()
        .enumerate()
        .map(|(i, model)| {
            let text = |key: &str| model[key].as_str().unwrap_or_default().to_owned();
            Candidate {
                model: text("id"),
                display_name: text("display_name"),
                family: text("family"),
                family_name: text("family_name"),
                score: scores[i],
                probability: probabilities.as_ref().map(|p| p[i]),
            }
        })
        .collect();
    result.results.sort_by(|a, b| b.score.total_cmp(&a.score));
    let first = &result.results[0];
    result.prediction.clone_from(&first.model);
    result.prediction_name.clone_from(&first.display_name);
    result.family_prediction_name.clone_from(&first.family_name);
    result.probability = first.probability;
    Ok(result)
}

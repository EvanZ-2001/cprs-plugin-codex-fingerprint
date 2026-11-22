//! 固定参考库的数字指纹归因及 CPA 兼容判定
mod codec;
mod features;
mod ranker;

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
    tau: f64,
}

static DETECTOR: LazyLock<Detector> = LazyLock::new(|| {
    let data =
        codec::decode(include_bytes!("../../data/shared_detector.bin")).expect("固定检测库损坏");
    let models: serde_json::Value =
        serde_json::from_slice(include_bytes!("../../data/models.json")).expect("固定模型库损坏");
    let header = &data.header;
    let entries = models["models"].as_array().expect("模型列表损坏");
    let ids: Vec<_> = entries.iter().map(|m| m["id"].clone()).collect();
    let calibration = &header["calibration"];
    assert_eq!(header["schema"], "shared-detector-v2");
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
    assert!(
        entries
            .iter()
            .zip(counts)
            .all(|(m, n)| m["response_count"].as_f64() == Some(n))
    );
    let tau = calibration["tau"].as_f64().expect("校准参数损坏");
    assert!((0.001..=1000.0).contains(&tau));
    Detector {
        ranker: data.ranker(entries.len()).expect("检测参数损坏"),
        models,
        tau,
    }
});

const LEGACY_REVISION: &str =
    "sha256:9ac93e5e580f5bac887f97a20bfae15d0a3ad08c6372e4b3552fce6708078a80";
static LEGACY_IDS: LazyLock<Vec<String>> = LazyLock::new(|| {
    serde_json::from_slice(include_bytes!("../../data/model-ids-64.json"))
        .expect("旧版模型列表损坏")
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
        LEGACY_REVISION => Some(LEGACY_IDS.contains(&model_id(model))),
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

pub fn validate_text(answer: &str, expected: u64) -> Result<(String, usize), &'static str> {
    if answer.len() > 64000 {
        return Err("回答过长");
    }
    let mut numbers = parse_numbers(answer);
    let text = if numbers.len() as u64 > expected {
        numbers.truncate(expected as usize);
        numbers
            .iter()
            .map(u32::to_string)
            .collect::<Vec<_>>()
            .join(", ")
    } else {
        answer.to_owned()
    };
    if (numbers.len() as u64) < minimum_numbers(expected) {
        return Err("有效数字不足");
    }
    Ok((text, numbers.len()))
}

pub fn analyze(outputs: &[Output]) -> Result<Attribution, &'static str> {
    let mut accepted = Vec::new();
    let diagnostics = outputs
        .iter()
        .enumerate()
        .map(|(index, o)| {
            let numbers = parse_numbers(&o.text);
            let minimum = minimum_numbers(o.expected_count);
            let valid = numbers.len() as u64 >= minimum;
            let diagnostic = Diagnostic {
                index,
                parsed_numbers: numbers.len(),
                minimum_numbers: minimum,
                accepted: valid,
            };
            if valid {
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
    let scores = detector.ranker.rank(&accepted).ok_or("无法计算指纹排名")?;
    let probabilities = (accepted.len() == 3).then(|| ranker::calibrate(&scores, detector.tau));
    if probabilities.is_none() {
        result.decision = "partial".into();
    }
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

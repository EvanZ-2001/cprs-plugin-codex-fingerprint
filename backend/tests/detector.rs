//! 与 上游固定金样比较归因、排名、概率及别名规则
use cprs_plugin_codex_fingerprint::detector::{self, Output};
use serde_json::Value;

fn compare(actual: &Value, expected: &Value, path: &str) {
    match (actual, expected) {
        (Value::Number(a), Value::Number(b)) => assert!(
            (a.as_f64().unwrap() - b.as_f64().unwrap()).abs() <= 1e-9,
            "{path}: {a} != {b}"
        ),
        (Value::Object(a), Value::Object(b)) => {
            for (key, value) in b {
                compare(
                    a.get(key).unwrap_or(&Value::Null),
                    value,
                    &format!("{path}.{key}"),
                );
            }
        }
        (Value::Array(a), Value::Array(b)) => {
            assert_eq!(a.len(), b.len(), "{path}");
            for (i, (a, b)) in a.iter().zip(b).enumerate() {
                compare(a, b, &format!("{path}[{i}]"));
            }
        }
        (Value::Array(a), Value::Null) if a.is_empty() => {}
        (Value::String(a), Value::Null) if a.is_empty() => {}
        _ => assert_eq!(actual, expected, "{path}"),
    }
}

#[test]
fn matches_all_reference_scores_and_probabilities() {
    let cases: Vec<Value> = serde_json::from_slice(include_bytes!("detector/golden.json")).unwrap();
    for (index, case) in cases.iter().enumerate() {
        let inputs: Vec<Output> = serde_json::from_value(case["outputs"].clone()).unwrap();
        let actual = serde_json::to_value(detector::analyze(&inputs).unwrap()).unwrap();
        compare(&actual, &case["expected"], &index.to_string());
    }
}

#[test]
fn astra_and_sol_are_equivalent_in_both_directions() {
    for left in ["gpt-6-astra", "gpt-6.1-sol", "openai/GPT-6.1-SOL"] {
        for right in ["gpt-6-astra", "gpt-6.1-sol"] {
            assert!(detector::equivalent(left, right));
        }
        assert!(!detector::equivalent(left, "gpt-6-sol"));
        assert!(!detector::equivalent(left, "gpt-6-luna"));
    }
    assert!(!detector::equivalent("", ""));
}

#[test]
fn numeric_validation_keeps_longest_run_and_rejects_short_outputs() {
    assert_eq!(
        detector::parse_numbers("生成 300 个：1,22,355,0,356,99。完成 4"),
        vec![1, 22, 355, 99]
    );
    assert_eq!(detector::parse_numbers("1,2 中文 3,4,5"), vec![3, 4, 5]);
    assert!(detector::validate_text(&"42,".repeat(164), 300).is_err());
    let output = Output {
        text: "42,".repeat(165),
        expected_count: 300,
    };
    let result = detector::analyze(&[output]).unwrap();
    assert_eq!(result.decision, "not_model");
    assert!(result.probability.is_none());
    assert!(result.results.is_empty());
}

#[test]
fn coverage_uses_the_bank_that_created_the_record() {
    let old = "sha256:9ac93e5e580f5bac887f97a20bfae15d0a3ad08c6372e4b3552fce6708078a80";
    for name in ["gpt-6.2-sol", "gpt-6.2-astra", "hy4", "gemini-4-neon"] {
        assert_eq!(detector::coverage_at(old, name), Some(false));
        assert!(detector::covers(name));
    }
    for name in ["openai/GPT-6.1-SOL", "gpt-6-astra", "deepseek-flash"] {
        assert!(detector::covers(name));
        assert_eq!(detector::coverage_at(old, name), Some(true));
    }
    assert!(!detector::equivalent("gpt-6.2-sol", "gpt-6.2-astra"));
    assert!(!detector::covers("unlisted-test-model"));
    assert_eq!(detector::coverage_at("other", "gpt-6.2-sol"), None);
}

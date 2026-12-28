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
        let result = detector::analyze(&inputs).unwrap();
        if result.probability.is_some() {
            assert_eq!(result.used_outputs, 3);
            let sum: f64 = result.results.iter().map(|r| r.probability.unwrap()).sum();
            assert!((sum - 1.0).abs() <= 1e-9);
        } else {
            assert!(result.results.iter().all(|r| r.probability.is_none()));
        }
        let actual = serde_json::to_value(result).unwrap();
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
    assert!(detector::analyze(&[]).is_err());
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
    for count in 1..=3 {
        let result = detector::analyze(&vec![output.clone(); count]).unwrap();
        assert_eq!(result.used_outputs, count);
        assert_eq!(result.decision, "not_model");
        assert!(result.probability.is_none());
        assert!(result.results.is_empty());
    }
}

#[test]
fn oversize_replies_keep_the_written_count_but_rank_only_requested_numbers() {
    let cases: Vec<Value> = serde_json::from_slice(include_bytes!("detector/golden.json")).unwrap();
    let mut inputs: Vec<Output> = serde_json::from_value(cases[0]["outputs"].clone()).unwrap();
    let original = &mut inputs[0];
    let numbers = detector::parse_numbers(&original.text);
    let prefix_len = original.expected_count as usize;
    original.text = numbers[..prefix_len]
        .iter()
        .map(u32::to_string)
        .collect::<Vec<_>>()
        .join(", ");
    let prefix = detector::analyze(&inputs).unwrap();
    inputs[0].text.push_str(&", 42".repeat(800));
    let full = detector::analyze(&inputs).unwrap();
    assert_eq!(
        detector::validate_text(&inputs[0].text, inputs[0].expected_count),
        Ok(prefix_len + 800)
    );
    assert_eq!(full.diagnostics[0].parsed_numbers, prefix_len + 800);
    assert_eq!(
        serde_json::to_value(full.sequence).unwrap(),
        serde_json::to_value(prefix.sequence).unwrap()
    );
    assert_eq!(
        serde_json::to_value(full.results).unwrap(),
        serde_json::to_value(prefix.results).unwrap()
    );
}

#[test]
fn coverage_uses_the_bank_that_created_the_record() {
    let bank64 = "sha256:9ac93e5e580f5bac887f97a20bfae15d0a3ad08c6372e4b3552fce6708078a80";
    let bank75 = "sha256:a55d4bb275b09b630d9deeeac5a119077869a40dc65132ffff0ab87e58b7c9e9";
    let bank82 = "sha256:46b98a0851359027e78ae621a21568a718e98ba5475140712630c48d85880b22";
    let bank83 = "sha256:a209ffa4f8b88620c884bbb3ae4494308b2a81d95996672f034413cb759ebf0f";
    for name in [
        "gemini-helium",
        "claude-opus-5.6",
        "claude-sonnet-5.6",
        "mistral-5-flash",
        "mistral-5-nano",
        "kimi-k3.2-flash",
        "hy4.1-flash",
    ] {
        assert_eq!(detector::coverage_at(bank83, name), Some(false));
        assert!(detector::covers(name));
    }
    assert_eq!(
        detector::coverage_at(bank83, "openai/GPT-6.1-SOL"),
        Some(true)
    );
    assert_eq!(
        detector::coverage_at(bank83, "deepseek-v4.1-flash-1214"),
        Some(true)
    );
    let bank84 = "sha256:0dd5c242c23eeda1b936e200faaf665e54fca95e2787065127c005e6dd346236";
    for name in ["openpangu-2.0-flash", "openpangu-2.0-pro"] {
        assert_eq!(detector::coverage_at(bank84, name), Some(true));
        assert_eq!(
            detector::coverage_at(detector::revision(), name),
            Some(false)
        );
    }
    let flash = "deepseek-v4.1-flash-1214";
    assert_eq!(detector::coverage_at(bank84, flash), Some(false));
    assert!(detector::covers(flash));
    assert!(!detector::equivalent("deepseek-flash", flash));
    assert!(detector::equivalent(
        "deepseek-flash",
        "deepseek-v4.1-flash-1017"
    ));
    for name in ["gpt-6.3-astra", "openai/GPT-6.3-ASTRA", "muse-ember-1.1"] {
        assert_eq!(detector::coverage_at(bank84, name), Some(true));
        for old in [bank64, bank75, bank82] {
            assert_eq!(detector::coverage_at(old, name), Some(false));
        }
        assert_eq!(
            detector::coverage_at(detector::revision(), name),
            Some(true)
        );
    }
    assert!(detector::equivalent(
        "openai/GPT-6.3-ASTRA",
        "gpt-6.3-astra"
    ));
    for other in ["gpt-6.2-astra", "gpt-6-astra", "gpt-6.1-sol"] {
        assert!(!detector::equivalent(other, "gpt-6.3-astra"));
        assert!(!detector::equivalent("gpt-6.3-astra", other));
    }
    for name in [
        "ergo-1.0",
        "glm-5.4",
        "minimax-m4",
        "qwen4-35b-a3b",
        "qwen4-max",
        "step-5",
        "swe-2.1",
    ] {
        assert_eq!(detector::coverage_at(bank75, name), Some(false));
        assert_eq!(detector::coverage_at(bank82, name), Some(true));
        assert_eq!(detector::coverage_at(bank64, name), Some(false));
        assert_eq!(
            detector::coverage_at(detector::revision(), name),
            Some(true)
        );
    }
    for name in ["gpt-6.2-sol", "gpt-6.2-astra", "hy4", "gemini-4-neon"] {
        assert_eq!(detector::coverage_at(bank82, name), Some(true));
        assert_eq!(detector::coverage_at(bank64, name), Some(false));
        assert_eq!(detector::coverage_at(bank75, name), Some(true));
        assert!(detector::covers(name));
    }
    for name in ["openai/GPT-6.1-SOL", "gpt-6-astra", "deepseek-flash"] {
        assert_eq!(detector::coverage_at(bank82, name), Some(true));
        assert!(detector::covers(name));
        assert_eq!(detector::coverage_at(bank64, name), Some(true));
        assert_eq!(detector::coverage_at(bank75, name), Some(true));
    }
    assert!(!detector::equivalent("gpt-6.2-sol", "gpt-6.2-astra"));
    assert!(!detector::covers("unlisted-test-model"));
    assert_eq!(detector::coverage_at("other", "gpt-6.2-sol"), None);
}

#[test]
fn transition_scores_keep_routing_separate_from_degradation() {
    use cprs_plugin_codex_fingerprint::storage::{Assessment, RULE_VERSION, Verdict};

    let cases: Vec<Value> = serde_json::from_slice(include_bytes!("detector/golden.json")).unwrap();
    for (sample, request, verdict) in [
        ("transition-gpt-5.4:group-2", "gpt-5.4", Verdict::Routed),
        (
            "transition-qwen3.8-flash:group-2",
            "qwen3.8-flash",
            Verdict::Routed,
        ),
        (
            "transition-gpt-6.2-sol:group-1",
            "gpt-6.2-sol",
            Verdict::Gray,
        ),
        (
            "transition-gpt-6.3-astra:xhigh:group-1:112",
            "gpt-6.3-astra",
            Verdict::Routed,
        ),
    ] {
        let case = cases.iter().find(|row| row["name"] == sample).unwrap();
        let inputs: Vec<Output> = serde_json::from_value(case["outputs"].clone()).unwrap();
        let result = detector::analyze(&inputs).unwrap();
        let assessment = Assessment::from_candidate(
            request,
            &result.prediction,
            result.probability,
            RULE_VERSION,
        )
        .unwrap();
        assert_eq!(assessment.verdict, verdict, "{sample}");
    }
}

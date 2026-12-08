//! 历史限制与同任务更新的幂等语义
use cprs_plugin_codex_fingerprint::storage::{Record, Usage, upsert};
#[test]
fn retains_twenty_newest_and_updates_without_duplicating() {
    let mut records = Vec::new();
    for i in 0..25 {
        upsert(
            &mut records,
            Record {
                id: i.to_string(),
                model: "gpt-6.1-sol".into(),
                reasoning_effort: None,
                time: String::new(),
                status: "queued".into(),
                error: None,
                duration_ms: 0,
                concurrency: 3,
                detector_revision: String::new(),
                rule_version: None,
                assessment: None,
                reference_covered: None,
                samples: Vec::new(),
                attribution: None,
                usage: Usage::default(),
                inspection: None,
            },
        );
    }
    assert_eq!(records.len(), 20);
    assert_eq!(records[0].id, "5");
    let mut last = records.last().unwrap().clone();
    last.status = "completed".into();
    upsert(&mut records, last);
    assert_eq!(records.len(), 20);
    assert_eq!(records.last().unwrap().status, "completed");
}

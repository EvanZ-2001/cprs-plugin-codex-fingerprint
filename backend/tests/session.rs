//! 真实 SDK 会话下的队列、范围拒绝、取消与持久化验证
mod support;
use gateway_plugin_sdk::{
    ErrorCode, PluginFault, Stage,
    call::{
        host::ModelEventBatch,
        model::{CanonicalEvent, ExecutionEvent, FinishReason, Usage},
    },
};
use serde_json::{Value, json};
use std::collections::HashMap;
use support::Peer;

#[derive(Default)]
struct FakeHost {
    state: HashMap<String, (u64, Value)>,
    allowed: bool,
    executions: usize,
    closes: usize,
    fail: bool,
    body_reads: usize,
    body: Vec<u8>,
    account_count: usize,
    execution_accounts: Vec<String>,
}
impl FakeHost {
    fn callback(&mut self, method: &str, params: &Value, payload: &[u8]) -> support::CallbackReply {
        let query: Value = serde_json::from_slice(payload).unwrap_or(Value::Null);
        match method {
            "host.keys.list" => Ok((
                json!({"keys":[{"id":"test-key","name":"测试 Key","enabled":true}],"next_cursor":null}),
                vec![],
            )),
            "host.http.dispatch" => {
                assert!(params["settings"].is_null());
                self.body_reads = 0;
                let uri = params["uri"].as_str().unwrap();
                let items = if uri.starts_with("/api/admin/account-groups/options?") {
                    json!([{"id":"test-group","name":"测试分组","enabled":true}])
                } else if uri.starts_with("/api/admin/accounts?provider=openai&") {
                    json!((0..self.account_count.max(1)).map(|i|json!({"id":if i==0{"test-account".to_owned()}else{format!("test-account-{}",i+1)},"name":"测试账号","email":null,"groups":[{"id":"test-group"}],"enabled":true})).collect::<Vec<_>>())
                } else {
                    panic!("意外路由 {uri}")
                };
                self.body =
                    serde_json::to_vec(&json!({"code":200,"data":{"items":items}})).unwrap();
                Ok((
                    json!({"status":200,"version":"HTTP/1.1","headers":[],"body":{"kind":"handle","handle":"directory-body"},"response":null,"session":false}),
                    vec![],
                ))
            }
            "host.http.body_read" => {
                self.body_reads += 1;
                if self.body_reads == 1 {
                    Ok((json!({"eof":false,"trailers":null}), self.body.clone()))
                } else {
                    Ok((json!({"eof":true,"trailers":null}), vec![]))
                }
            }
            "host.data.access.check" => {
                assert_eq!(query["client_key_id"], "test-key");
                Ok((json!({}),serde_json::to_vec(&json!({"schema_version":1,"client_key_id":"test-key","accounts":query["account_ids"].as_array().unwrap().iter().map(|id|json!({"account_id":id,"allowed":self.allowed})).collect::<Vec<_>>()})).unwrap()))
            }
            "host.state.get" => {
                let record=self.state.get(&format!("{}:{}",params["namespace"].as_str().unwrap(),params["key"].as_str().unwrap())).map(|(version,value)|json!({"version":version,"schema_version":1,"value":value}));
                Ok((json!({"record":record}), vec![]))
            }
            "host.state.put" => {
                let key = format!(
                    "{}:{}",
                    params["namespace"].as_str().unwrap(),
                    params["key"].as_str().unwrap()
                );
                let old = self.state.get(&key).map(|(v, _)| *v);
                assert_eq!(params["expected_version"], json!(old));
                let version = old.unwrap_or_default() + 1;
                self.state.insert(key, (version, params["value"].clone()));
                Ok((json!({"version":version}), vec![]))
            }
            "host.state.delete" => {
                let key = format!(
                    "{}:{}",
                    params["namespace"].as_str().unwrap(),
                    params["key"].as_str().unwrap()
                );
                self.state.remove(&key);
                Ok((json!({"deleted":true}), vec![]))
            }
            "host.model.execute_stream" => {
                assert!(
                    params["account_id"]
                        .as_str()
                        .unwrap()
                        .starts_with("test-account")
                );
                self.execution_accounts
                    .push(params["account_id"].as_str().unwrap().into());
                assert_eq!(params["client_key_id"], "test-key");
                assert_eq!(params["provider"], "openai");
                let body: Value = serde_json::from_slice(payload).unwrap();
                assert_eq!(body["model"], "gpt-6.1-sol");
                assert!(!body["store"].as_bool().unwrap());
                assert!(payload.len() > 30000);
                self.executions += 1;
                if self.fail {
                    let mut error =
                        PluginFault::new(ErrorCode::Rejected, "private data must not be persisted");
                    error.http_status = Some(429);
                    return Err(error);
                }
                Ok((
                    json!({"request_id":format!("r{}",self.executions),"stream":format!("s{}",self.executions)}),
                    vec![],
                ))
            }
            "host.model.stream_read" => {
                let golden: Vec<Value> =
                    serde_json::from_slice(include_bytes!("detector/golden.json")).unwrap();
                let batch = ModelEventBatch {
                    events: vec![
                        ExecutionEvent::canonical(CanonicalEvent::TextDelta {
                            index: 0,
                            text: golden[0]["outputs"][0]["text"].as_str().unwrap().into(),
                        }),
                        ExecutionEvent::canonical(CanonicalEvent::Usage {
                            usage: Usage {
                                input_tokens: Some(14000),
                                output_tokens: Some(800),
                                reasoning_tokens: Some(0),
                                ..Usage::default()
                            },
                        }),
                        ExecutionEvent::canonical(CanonicalEvent::Completed {
                            id: "response-test".into(),
                            model: Some("gpt-6.1-sol".into()),
                            reason: FinishReason::Stop,
                        }),
                    ],
                };
                Ok((json!({"events":3,"end":true}), batch.encode().unwrap()))
            }
            "host.model.stream_close" => {
                self.closes += 1;
                Ok((json!({}), vec![]))
            }
            _ => panic!("未预期回调 {method}"),
        }
    }
}
fn run(group: &str) -> Value {
    json!({"accountIds":["test-account"],"groupId":group,"clientKeyId":"test-key","model":"gpt-6.1-sol","concurrency":3})
}

#[tokio::test]
async fn manual_run_is_pinned_and_persists_after_new_session() {
    let mut peer = Peer::start().await;
    let mut fake = FakeHost {
        allowed: true,
        ..FakeHost::default()
    };
    let (status, value) = peer
        .api("POST", "api/run", Some(run("test-group")), |m, p, b| {
            fake.callback(m, p, b)
        })
        .await;
    assert_eq!(status, 200);
    assert_eq!(value["started"], 1);
    assert_eq!(fake.executions, 0);
    peer.call_with(
        "plugin.reconcile",
        Stage::Maintenance,
        json!({}),
        vec![],
        |m, p, b| fake.callback(m, p, b),
    )
    .await;
    assert_eq!(fake.executions, 3);
    assert_eq!(fake.closes, 3);
    let record = fake.state["history:test-account"].1["records"][0].clone();
    assert_eq!(record["status"], "completed");
    assert_eq!(record["usage"]["input_tokens"], 42000);
    assert!(record["samples"].as_array().unwrap().is_empty());
    drop(peer);
    let mut peer = Peer::start().await;
    let (status, reloaded) = peer
        .api(
            "POST",
            "api/record",
            Some(json!({"accountId":"test-account","id":record["id"]})),
            |m, p, b| fake.callback(m, p, b),
        )
        .await;
    assert_eq!(status, 200);
    assert_eq!(record["id"], reloaded["id"]);
    assert_eq!(reloaded["samples"].as_array().unwrap().len(), 3);
    let (status, _) = peer
        .api(
            "POST",
            "api/clear",
            Some(json!({"accountIds":["test-account"]})),
            |m, p, b| fake.callback(m, p, b),
        )
        .await;
    assert_eq!(status, 200);
    assert_eq!(fake.state["history:test-account"].1["records"], json!([]));
}

#[tokio::test]
async fn rejects_wrong_group_and_key_before_any_execution_or_state_write() {
    let mut peer = Peer::start().await;
    let mut fake = FakeHost::default();
    for group in ["other-group", "test-group"] {
        let (status, _) = peer
            .api("POST", "api/run", Some(run(group)), |m, p, b| {
                fake.callback(m, p, b)
            })
            .await;
        assert_eq!(status, 400);
    }
    assert!(fake.state.is_empty());
    assert_eq!(fake.executions, 0);
}

#[tokio::test]
async fn cancelled_queued_work_never_calls_a_model() {
    let mut peer = Peer::start().await;
    let mut fake = FakeHost {
        allowed: true,
        ..FakeHost::default()
    };
    peer.api("POST", "api/run", Some(run("test-group")), |m, p, b| {
        fake.callback(m, p, b)
    })
    .await;
    let (status, _) = peer
        .api(
            "POST",
            "api/cancel",
            Some(json!({"accountIds":["test-account"]})),
            |m, p, b| fake.callback(m, p, b),
        )
        .await;
    assert_eq!(status, 200);
    peer.call_with(
        "plugin.reconcile",
        Stage::Maintenance,
        json!({}),
        vec![],
        |m, p, b| fake.callback(m, p, b),
    )
    .await;
    assert_eq!(fake.executions, 0);
    assert_eq!(
        fake.state["history:test-account"].1["records"][0]["status"],
        "cancelled"
    );
}

#[tokio::test]
async fn quota_rejection_is_not_retried_or_saved_with_private_error() {
    let mut peer = Peer::start().await;
    let mut fake = FakeHost {
        allowed: true,
        fail: true,
        ..FakeHost::default()
    };
    peer.api("POST", "api/run", Some(run("test-group")), |m, p, b| {
        fake.callback(m, p, b)
    })
    .await;
    peer.call_with(
        "plugin.reconcile",
        Stage::Maintenance,
        json!({}),
        vec![],
        |m, p, b| fake.callback(m, p, b),
    )
    .await;
    assert_eq!(fake.executions, 3);
    assert_eq!(fake.closes, 0);
    let record = &fake.state["history:test-account"].1["records"][0];
    assert_eq!(record["status"], "failed");
    assert!(!record.to_string().contains("private data"));
}

#[tokio::test]
async fn snapshot_uses_native_readonly_groups_and_nonsecret_keys() {
    let mut peer = Peer::start().await;
    let mut fake = FakeHost::default();
    let (status, snapshot) = peer
        .api("GET", "api/snapshot", None, |m, p, b| {
            fake.callback(m, p, b)
        })
        .await;
    assert_eq!(status, 200, "{snapshot}");
    assert_eq!(snapshot["groups"][0]["name"], "测试分组");
    assert_eq!(snapshot["accounts"][0]["id"], "test-account");
    assert_eq!(snapshot["keys"][0]["id"], "test-key");
    assert_eq!(fake.executions, 0);
}

#[tokio::test]
async fn batch_pins_each_account_and_defaults_to_serial_challenges() {
    let mut peer = Peer::start().await;
    let mut fake = FakeHost {
        allowed: true,
        account_count: 2,
        ..FakeHost::default()
    };
    let mut request = run("test-group");
    request["accountIds"] = json!(["test-account", "test-account-2"]);
    request.as_object_mut().unwrap().remove("concurrency");
    let (status, result) = peer
        .api("POST", "api/run", Some(request), |m, p, b| {
            fake.callback(m, p, b)
        })
        .await;
    assert_eq!(status, 200);
    assert_eq!(result["started"], 2);
    peer.call_with(
        "plugin.reconcile",
        Stage::Maintenance,
        json!({}),
        vec![],
        |m, p, b| fake.callback(m, p, b),
    )
    .await;
    assert_eq!(fake.executions, 6);
    for account in ["test-account", "test-account-2"] {
        assert_eq!(
            fake.execution_accounts
                .iter()
                .filter(|a| a.as_str() == account)
                .count(),
            3
        );
        let record = &fake.state[&format!("history:{account}")].1["records"][0];
        assert_eq!(record["status"], "completed");
        assert_eq!(record["concurrency"], 1);
    }
}

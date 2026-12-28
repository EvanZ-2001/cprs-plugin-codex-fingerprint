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
    expected_model: Option<String>,
    expected_effort: Option<String>,
    transient_failures: usize,
    body_reads: usize,
    body: Vec<u8>,
    account_count: usize,
    execution_accounts: Vec<String>,
    key_groups: Option<Vec<String>>,
    key_enabled: Option<bool>,
    denied_accounts: Vec<String>,
    duplicate_account: bool,
    accepted_attempts: Option<usize>,
    sample_text: Option<String>,
}
impl FakeHost {
    fn callback(&mut self, method: &str, params: &Value, payload: &[u8]) -> support::CallbackReply {
        let query: Value = serde_json::from_slice(payload).unwrap_or(Value::Null);
        match method {
            "host.data.keys.get" => Ok((json!({}), serde_json::to_vec(&json!({"schema_version":1,"client_key_id":"test-key","enabled":self.key_enabled.unwrap_or(true),"group_ids":self.key_groups.clone().unwrap_or_else(||vec!["test-group".into()])})).unwrap())),
            "host.data.accounts.list" => {
                let mut accounts=(0..self.account_count.max(1)).map(|i| json!({"account_id":if i==0{"test-account".to_owned()}else{format!("test-account-{}",i+1)},"provider_id":"openai","name":"模拟账号","email":null,"group_ids":[],"enabled":true,"updated_at_ms":0})).collect::<Vec<_>>();
                if self.duplicate_account { accounts.push(accounts[0].clone()); }
                Ok((json!({}),serde_json::to_vec(&json!({"schema_version":1,"accounts":accounts,"next_cursor":null})).unwrap()))
            }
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
                Ok((json!({}),serde_json::to_vec(&json!({"schema_version":1,"client_key_id":"test-key","accounts":query["account_ids"].as_array().unwrap().iter().map(|id|json!({"account_id":id,"allowed":self.allowed && !self.denied_accounts.iter().any(|a| id.as_str()==Some(a))})).collect::<Vec<_>>()})).unwrap()))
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
                assert_eq!(body["model"], self.expected_model.as_deref().unwrap_or("gpt-6.1-sol"));
                assert!(!body["store"].as_bool().unwrap());
                assert!(payload.len() > 30000);
                let reasoning = &body["reasoning"];
                assert_eq!(reasoning["context"], "all_turns");
                match &self.expected_effort {
                    Some(effort) => assert_eq!(reasoning["effort"].as_str(), Some(effort.as_str())),
                    None => assert!(reasoning.get("effort").is_none()),
                }
                self.executions += 1;
                if self.transient_failures > 0 {
                    self.transient_failures -= 1;
                    let mut fault = PluginFault::new(ErrorCode::Upstream, "临时故障");
                    fault.http_status = Some(503);
                    return Err(fault);
                }
                if self.fail || self.accepted_attempts.is_some_and(|limit| self.executions > limit) {
                    let mut error =
                        PluginFault::new(ErrorCode::Rejected, "private data must not be persisted");
                    error.http_status = Some(429);
                    error.response = Some(Box::new(gateway_plugin_sdk::FaultResponse {
                        status: 429,
                        content_type: Some(b"text/plain".to_vec()),
                        headers: Vec::new(),
                        body: b"private upstream response".to_vec(),
                    }));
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
                            text: self.sample_text.clone().unwrap_or_else(|| golden[0]["outputs"][0]["text"].as_str().unwrap().into()),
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
    let (status, snapshot) = peer
        .api("GET", "api/snapshot", None, |m, p, b| {
            fake.callback(m, p, b)
        })
        .await;
    assert_eq!(status, 200);
    let queued = &snapshot["accounts"][0]["records"][0];
    assert_eq!(queued["verdict"], "queued");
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
    assert!(record.get("verdict").is_none());
    drop(peer);
    let mut peer = Peer::start().await;
    let (status, snapshot) = peer
        .api("GET", "api/snapshot", None, |m, p, b| {
            fake.callback(m, p, b)
        })
        .await;
    assert_eq!(status, 200);
    let history = snapshot["accounts"][0]["records"].as_array().unwrap();
    assert_eq!(history.len(), 1);
    assert_eq!(history[0]["id"], queued["id"]);
    let saved: cprs_plugin_codex_fingerprint::storage::Record =
        serde_json::from_value(record.clone()).unwrap();
    assert_eq!(
        history[0]["verdict"],
        cprs_plugin_codex_fingerprint::inspection::classify(&saved)
    );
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
    assert_eq!(history[0]["verdict"], reloaded["verdict"]);
    assert_eq!(history[0]["rule_version"], 3);
    assert_eq!(history[0]["assessment"], reloaded["assessment"]);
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
    let (status, detail) = peer
        .api(
            "POST",
            "api/record",
            Some(json!({"accountId":"test-account","id":record["id"]})),
            |method, params, payload| fake.callback(method, params, payload),
        )
        .await;
    assert_eq!(status, 200);
    assert!(!detail.to_string().contains("private"));
    assert!(detail.to_string().contains("HTTP 429"));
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

async fn create_plan(peer: &mut Peer, fake: &mut FakeHost) -> String {
    let v = fake.state.get("inspections:catalog").map(|x| x.0);
    let (status,result)=peer.api("POST","api/inspection/save",Some(json!({"id":null,"expectedVersion":v,"name":"三组巡检","clientKeyId":"test-key","model":"gpt-6.1-sol","intervalHours":6,"concurrency":1,"notify":false})),|m,p,b|fake.callback(m,p,b)).await;
    assert_eq!(status, 200, "{result}");
    result["id"].as_str().unwrap().into()
}
async fn plan_action(peer: &mut Peer, fake: &mut FakeHost, id: &str, action: &str) -> (u64, Value) {
    let v = fake.state.get("inspections:catalog").map(|x| x.0);
    peer.api(
        "POST",
        "api/inspection/action",
        Some(json!({"id":id,"action":action,"expectedVersion":v})),
        |m, p, b| fake.callback(m, p, b),
    )
    .await
}
async fn maintain(peer: &mut Peer, fake: &mut FakeHost) {
    let reply = peer
        .call_with(
            "plugin.reconcile",
            Stage::Maintenance,
            json!({}),
            vec![],
            |m, p, b| fake.callback(m, p, b),
        )
        .await;
    support::result(&reply);
}
#[tokio::test]
async fn inspection_follows_all_groups_deduplicates_and_enforces_access() {
    let mut peer = Peer::start().await;
    let mut fake = FakeHost {
        allowed: true,
        account_count: 3,
        key_groups: Some(vec!["g3".into(), "g1".into(), "g2".into()]),
        duplicate_account: true,
        denied_accounts: vec!["test-account-3".into()],
        ..Default::default()
    };
    let id = create_plan(&mut peer, &mut fake).await;
    assert_eq!(
        fake.state["inspections:catalog"].1["plans"][0]["enabled"],
        false
    );
    assert_eq!(plan_action(&mut peer, &mut fake, &id, "run").await.0, 200);
    assert_eq!(plan_action(&mut peer, &mut fake, &id, "run").await.0, 409);
    maintain(&mut peer, &mut fake).await;
    assert_eq!(fake.executions, 6);
    let round_id = fake.state["inspections:catalog"].1["plans"][0]["rounds"][0]
        .as_str()
        .unwrap();
    let r = &fake.state[&format!("rounds:{round_id}")].1;
    assert_eq!(r["groupIds"], json!(["g1", "g2", "g3"]));
    assert_eq!(r["entries"].as_array().unwrap().len(), 2);
    assert_eq!(r["status"], "completed");
    // 下一轮新绑定与新增账号直接生效，不依赖后台账号facts中的缺失group_ids。
    fake.key_groups = Some(vec!["g4".into()]);
    fake.account_count = 4;
    fake.denied_accounts = vec![
        "test-account".into(),
        "test-account-2".into(),
        "test-account-3".into(),
    ];
    assert_eq!(plan_action(&mut peer, &mut fake, &id, "run").await.0, 200);
    maintain(&mut peer, &mut fake).await;
    assert_eq!(fake.executions, 9);
    assert_eq!(
        fake.execution_accounts
            .iter()
            .filter(|s| s.as_str() == "test-account-4")
            .count(),
        3
    );
}
#[tokio::test]
async fn schedule_waits_for_due_and_does_not_replay_after_restart() {
    let mut peer = Peer::start().await;
    let mut fake = FakeHost {
        allowed: true,
        ..Default::default()
    };
    let id = create_plan(&mut peer, &mut fake).await;
    assert_eq!(
        plan_action(&mut peer, &mut fake, &id, "enable").await.0,
        200
    );
    let next = fake.state["inspections:catalog"].1["plans"][0]["nextAt"]
        .as_i64()
        .unwrap();
    assert!((21595..=21605).contains(&(next - chrono::Utc::now().timestamp())));
    let original_due = next - 3600;
    let catalog = &mut fake.state.get_mut("inspections:catalog").unwrap().1;
    catalog["plans"][0]["nextAt"] = json!(original_due);
    catalog["plans"][0]["outcomes"] = json!({"test-account":"mismatch"});
    let version = fake.state["inspections:catalog"].0;
    let edit = json!({"id":id,"expectedVersion":version,"name":"三组巡检","clientKeyId":"test-key","model":"gpt-6.1-sol","intervalHours":6,"concurrency":1,"notify":false,"reasoningEffort":"max"});
    let (status, _) = peer
        .api(
            "POST",
            "api/inspection/save",
            Some(edit.clone()),
            |m, p, b| fake.callback(m, p, b),
        )
        .await;
    assert_eq!(status, 200);
    let plan = &fake.state["inspections:catalog"].1["plans"][0];
    assert_eq!(plan["nextAt"], original_due);
    assert_eq!(plan["outcomes"], json!({}));
    let mut repeat = edit;
    repeat["expectedVersion"] = json!(fake.state["inspections:catalog"].0);
    let (status, _) = peer
        .api("POST", "api/inspection/save", Some(repeat), |m, p, b| {
            fake.callback(m, p, b)
        })
        .await;
    assert_eq!(status, 200);
    assert_eq!(
        fake.state["inspections:catalog"].1["plans"][0]["nextAt"],
        original_due
    );
    fake.expected_effort = Some("max".into());
    maintain(&mut peer, &mut fake).await;
    assert_eq!(fake.executions, 0);
    fake.state.get_mut("inspections:catalog").unwrap().1["plans"][0]["nextAt"] =
        json!(chrono::Utc::now().timestamp() - 1);
    maintain(&mut peer, &mut fake).await;
    assert_eq!(fake.executions, 3);
    let plan = &fake.state["inspections:catalog"].1["plans"][0];
    let round = &fake.state[&format!("rounds:{}", plan["rounds"][0].as_str().unwrap())].1;
    assert_eq!(round["reasoningEffort"], "max");
    assert_eq!(round["trigger"], "scheduled");
    assert_eq!(
        fake.state["history:test-account"].1["records"][0]["reasoning_effort"],
        "max"
    );
    maintain(&mut peer, &mut fake).await;
    assert_eq!(fake.executions, 3);
    fake.state.get_mut("inspections:catalog").unwrap().1["plans"][0]["nextAt"] =
        json!(chrono::Utc::now().timestamp() - 86400);
    drop(peer);
    let mut peer = Peer::start().await;
    maintain(&mut peer, &mut fake).await;
    assert_eq!(fake.executions, 3);
    assert!(
        fake.state["inspections:catalog"].1["plans"][0]["nextAt"]
            .as_i64()
            .unwrap()
            > chrono::Utc::now().timestamp()
    );
}
#[tokio::test]
async fn revoked_or_unbound_key_pauses_without_calls_and_no_global_fallback() {
    for groups in [Some(Vec::new()), Some(vec!["test-group".into()])] {
        let mut peer = Peer::start().await;
        let mut fake = FakeHost {
            allowed: true,
            ..Default::default()
        };
        let id = create_plan(&mut peer, &mut fake).await;
        plan_action(&mut peer, &mut fake, &id, "enable").await;
        fake.key_enabled = Some(groups.as_ref().is_some_and(Vec::is_empty));
        fake.key_groups = groups;
        fake.state.get_mut("inspections:catalog").unwrap().1["plans"][0]["nextAt"] =
            json!(chrono::Utc::now().timestamp() - 1);
        maintain(&mut peer, &mut fake).await;
        assert_eq!(fake.executions, 0);
        assert_eq!(
            fake.state["inspections:catalog"].1["plans"][0]["enabled"],
            false
        );
        assert!(fake.state["inspections:catalog"].1["plans"][0]["pausedReason"].is_string());
    }
}
#[tokio::test]
async fn interrupted_round_is_not_resubmitted_and_cancel_does_not_touch_manual_jobs() {
    let mut peer = Peer::start().await;
    let mut fake = FakeHost {
        allowed: true,
        ..Default::default()
    };
    let id = create_plan(&mut peer, &mut fake).await;
    plan_action(&mut peer, &mut fake, &id, "run").await;
    drop(peer);
    let mut peer = Peer::start().await;
    maintain(&mut peer, &mut fake).await;
    assert_eq!(fake.executions, 0);
    let rid = fake.state["inspections:catalog"].1["plans"][0]["rounds"][0]
        .as_str()
        .unwrap();
    assert_eq!(
        fake.state[&format!("rounds:{rid}")].1["status"],
        "interrupted"
    );
    plan_action(&mut peer, &mut fake, &id, "run").await;
    plan_action(&mut peer, &mut fake, &id, "stop").await;
    maintain(&mut peer, &mut fake).await;
    assert_eq!(fake.executions, 0);
}
#[tokio::test]
async fn key_rebound_after_queue_prevents_execution_until_next_round() {
    let mut peer = Peer::start().await;
    let mut fake = FakeHost {
        allowed: true,
        ..Default::default()
    };
    let id = create_plan(&mut peer, &mut fake).await;
    plan_action(&mut peer, &mut fake, &id, "run").await;
    fake.key_groups = Some(vec!["new-group".into()]);
    maintain(&mut peer, &mut fake).await;
    assert_eq!(fake.executions, 0);
    plan_action(&mut peer, &mut fake, &id, "run").await;
    maintain(&mut peer, &mut fake).await;
    assert_eq!(fake.executions, 3);
}

#[tokio::test]
async fn stopping_busy_inspection_does_not_cancel_existing_manual_detection() {
    let mut peer = Peer::start().await;
    let mut fake = FakeHost {
        allowed: true,
        ..Default::default()
    };
    let id = create_plan(&mut peer, &mut fake).await;
    peer.api("POST", "api/run", Some(run("test-group")), |m, p, b| {
        fake.callback(m, p, b)
    })
    .await;
    plan_action(&mut peer, &mut fake, &id, "run").await;
    plan_action(&mut peer, &mut fake, &id, "stop").await;
    maintain(&mut peer, &mut fake).await;
    assert_eq!(fake.executions, 3);
    assert_eq!(
        fake.state["history:test-account"].1["records"][0]["status"],
        "completed"
    );
}

#[tokio::test]
async fn overlapping_plans_share_account_mutex_and_stale_edits_are_rejected() {
    let mut peer = Peer::start().await;
    let mut fake = FakeHost {
        allowed: true,
        ..Default::default()
    };
    let first = create_plan(&mut peer, &mut fake).await;
    let old = fake.state["inspections:catalog"].0;
    let second = create_plan(&mut peer, &mut fake).await;
    let (status, _) = peer
        .api(
            "POST",
            "api/inspection/action",
            Some(json!({"id":first,"action":"enable","expectedVersion":old})),
            |m, p, b| fake.callback(m, p, b),
        )
        .await;
    assert_eq!(status, 409);
    plan_action(&mut peer, &mut fake, &first, "run").await;
    plan_action(&mut peer, &mut fake, &second, "run").await;
    maintain(&mut peer, &mut fake).await;
    assert_eq!(fake.executions, 3);
    let rid = fake.state["inspections:catalog"].1["plans"][1]["rounds"][0]
        .as_str()
        .unwrap();
    assert_eq!(
        fake.state[&format!("rounds:{rid}")].1["entries"][0]["status"],
        "busy"
    );
}

#[tokio::test]
async fn uncovered_model_routes_to_a_known_model_with_notifications_disabled_globally() {
    let mut peer = Peer::start().await;
    let mut fake = FakeHost {
        allowed: true,
        expected_model: Some("future-model".into()),
        ..Default::default()
    };
    let (status, plan) = peer.api("POST", "api/inspection/save", Some(json!({
        "name":"库外巡检","clientKeyId":"test-key","model":"future-model","intervalHours":48,
        "concurrency":1,"notify":true
    })), |m,p,b| fake.callback(m,p,b)).await;
    assert_eq!(status, 200);
    let id = plan["id"].as_str().unwrap();
    fake.state.get_mut("inspections:catalog").unwrap().1["plans"][0]["outcomes"] =
        json!({"test-account":"degraded"});
    for n in 1..=2 {
        assert_eq!(plan_action(&mut peer, &mut fake, id, "run").await.0, 200);
        maintain(&mut peer, &mut fake).await;
        let plan = &fake.state["inspections:catalog"].1["plans"][0];
        let rid = plan["rounds"]
            .as_array()
            .unwrap()
            .last()
            .unwrap()
            .as_str()
            .unwrap();
        let round = &fake.state[&format!("rounds:{rid}")].1;
        assert_eq!(round["referenceCovered"], false);
        assert_eq!(round["entries"][0]["status"], "routed");
        assert_eq!(round["entries"][0]["recovered"], false);
        assert!(round["entries"][0].get("recoveredFrom").is_none());
        assert!(round["entries"][0]["identifiedModel"].is_string());
        assert_eq!(round["ruleVersion"], 3);
        assert_eq!(plan["outcomes"], json!({}));
        assert_eq!(round["notification"]["status"], "not_needed");
        assert_eq!(round["notification"]["text"], "");
        assert_eq!(fake.executions, n * 3);
        let record = fake.state["history:test-account"].1["records"]
            .as_array()
            .unwrap()
            .last()
            .unwrap();
        assert_eq!(record["reference_covered"], false);
        assert_eq!(record["status"], "completed");
    }
}

#[tokio::test]
async fn record_snapshot_and_round_distinguish_partial_not_model_from_missing_evidence() {
    for (accepted, not_model, verdict) in [
        (1, true, "gray"),
        (2, true, "gray"),
        (3, true, "gray"),
        (1, false, "inconclusive"),
        (2, false, "inconclusive"),
        (0, false, "failed"),
    ] {
        let mut peer = Peer::start().await;
        let mut fake = FakeHost {
            allowed: true,
            accepted_attempts: Some(accepted),
            sample_text: not_model.then(|| "42,".repeat(200)),
            ..Default::default()
        };
        let plan_id = create_plan(&mut peer, &mut fake).await;
        assert_eq!(
            plan_action(&mut peer, &mut fake, &plan_id, "run").await.0,
            200
        );
        maintain(&mut peer, &mut fake).await;
        let (_, view) = peer
            .api("GET", "api/snapshot", None, |m, p, b| {
                fake.callback(m, p, b)
            })
            .await;
        let record = &view["accounts"][0]["records"][0];
        assert_eq!(record["verdict"], verdict, "{accepted} {not_model}");
        let (_, detail) = peer
            .api(
                "POST",
                "api/record",
                Some(json!({"accountId":"test-account","id":record["id"]})),
                |m, p, b| fake.callback(m, p, b),
            )
            .await;
        let (_, overview) = peer
            .api("GET", "api/inspection", None, |m, p, b| {
                fake.callback(m, p, b)
            })
            .await;
        let round = &overview["rounds"][0];
        let entry = &round["entries"][0];
        assert_eq!(detail["verdict"], verdict);
        assert_eq!(entry["status"], verdict);
        assert_eq!(round["notification"]["status"], "not_needed");
        assert_eq!(round["canRetry"], false);
        if accepted > 0 {
            assert_eq!(entry["usedOutputs"], accepted);
            assert_eq!(detail["attribution"]["used_outputs"], accepted);
        }
        if not_model {
            assert_eq!(record["assessment"]["reason"], "not_model");
            assert_eq!(entry["reason"], "not_model");
            assert_eq!(detail["attribution"]["results"], json!([]));
        }
        assert!(entry["identifiedModel"].is_null() && entry["probability"].is_null());
        assert_eq!(fake.executions, 3);
    }
}

#[tokio::test]
async fn recent_history_uses_current_threshold_for_versioned_and_unversioned_records() {
    let mut peer = Peer::start().await;
    let mut fake = FakeHost {
        allowed: true,
        ..Default::default()
    };
    let (status, _) = peer
        .api("POST", "api/run", Some(run("test-group")), |m, p, b| {
            fake.callback(m, p, b)
        })
        .await;
    assert_eq!(status, 200);
    maintain(&mut peer, &mut fake).await;
    let records = fake.state.get_mut("history:test-account").unwrap().1["records"]
        .as_array_mut()
        .unwrap();
    let row = &mut records[0];
    row["rule_version"] = json!(1);
    row["assessment"] = json!({"verdict":"gray","reason":"below_threshold"});
    row["attribution"]["prediction"] = json!("gpt-6-astra");
    row["attribution"]["probability"] = json!(0.80);
    let mut previous = row.clone();
    previous["id"] = json!("previous");
    previous["rule_version"] = json!(2);
    previous["attribution"]["probability"] = json!(0.90);
    let mut legacy = row.clone();
    legacy["id"] = json!("old");
    legacy.as_object_mut().unwrap().remove("rule_version");
    legacy.as_object_mut().unwrap().remove("assessment");
    legacy["detector_revision"] =
        json!("sha256:a55d4bb275b09b630d9deeeac5a119077869a40dc65132ffff0ab87e58b7c9e9");
    records.push(legacy);
    records.push(previous);
    let original = records.clone();
    let (status, view) = peer
        .api("GET", "api/snapshot", None, |m, p, b| {
            fake.callback(m, p, b)
        })
        .await;
    assert_eq!(status, 200);
    let restored = &view["accounts"][0]["records"];
    assert_eq!(restored.as_array().unwrap().len(), 3);
    for record in restored.as_array().unwrap() {
        assert_eq!(record["assessment"]["model"], "gpt-6-astra");
        assert_eq!(record["verdict"], "consistent");
        assert_eq!(record["rule_version"], 3);
    }
    let stored = &fake.state["history:test-account"].1["records"];
    assert_eq!(stored.as_array().unwrap(), &original);
}

#[tokio::test]
async fn legacy_pending_messages_and_retries_are_filtered_by_original_evidence() {
    let mut fake = FakeHost::default();
    let mut peer = Peer::start().await;
    let id = create_plan(&mut peer, &mut fake).await;
    drop(peer);

    let plan = &mut fake.state.get_mut("inspections:catalog").unwrap().1["plans"][0];
    plan["notify"] = json!(true);
    plan.as_object_mut().unwrap().remove("outcomeRuleVersion");
    plan["rounds"] = json!(["mixed", "recovery", "versioned", "no_alert"]);
    plan["outcomes"] = json!({"luna":"mismatch","low":"mismatch","unknown":"mismatch"});
    let entry = |name: &str, candidate: &str, p: f64, status: &str, recovered: bool| {
        json!({
            "accountId":name,"name":name,"recordId":name,"status":status,"prediction":candidate,
            "probability":p,"error":null,"recovered":recovered
        })
    };
    let mixed = vec![
        entry("luna", "gpt-6-luna", 0.85, "mismatch", false),
        entry("back", "gpt-6-luna", 0.95, "mismatch", false),
        entry("route", "gpt-6.2-sol", 0.96, "mismatch", false),
        entry("low", "gpt-6-luna", 0.84999, "mismatch", false),
        entry("unknown", "invalid/unknown", 1.0, "mismatch", false),
    ];
    let recovery = vec![
        entry("back", "gpt-6-astra/6.1-sol", 0.96, "consistent", true),
        entry("route", "gpt-6-astra/6.1-sol", 0.86, "consistent", true),
        entry("low", "gpt-6-astra/6.1-sol", 0.99, "consistent", true),
    ];
    let mut versioned = entry("archived", "gpt-6.2-sol", 0.90, "routed", false);
    versioned["identifiedModel"] = json!("gpt-6.2-sol");
    let ineligible = vec![entry("low", "gpt-6.2-sol", 0.80, "mismatch", false)];
    for (rid, entries, status) in [
        ("mixed", mixed, "pending"),
        ("recovery", recovery, "pending"),
        ("versioned", vec![versioned], "pending"),
        ("no_alert", ineligible, "failed"),
    ] {
        let mut r = json!({"id":rid,"planId":id,"planName":"history","model":"gpt-6.1-sol",
            "trigger":"manual","startedAt":1,"finishedAt":2,"status":"completed","groupIds":[],
            "entries":entries,"error":null,"notification":{"status":status,"attempts":1,
                "next_at":9999999999i64,"error":null,"text":"outdated body"}});
        if rid == "versioned" {
            r["ruleVersion"] = json!(1);
        }
        fake.state.insert(format!("rounds:{rid}"), (1, r));
    }

    // 非法模拟配置可测试确定失败及人工重试；不会建立网络连接。
    let mut peer = Peer::configured(
        json!({"telegramEnabled":true,"telegramChatId":"1","telegramBotToken":"bad token"}),
    )
    .await;
    let (status, snapshot) = peer
        .api("GET", "api/inspection", None, |m, p, b| {
            fake.callback(m, p, b)
        })
        .await;
    assert_eq!(status, 200, "{snapshot}");
    assert_eq!(snapshot["rounds"][0]["id"], "no_alert");
    assert_eq!(snapshot["rounds"][0]["canRetry"], false);
    let archived = &fake.state["rounds:versioned"].1;
    assert_eq!(archived["entries"][0]["status"], "routed");
    assert_eq!(archived["notification"]["status"], "not_needed");
    assert_eq!(archived["notification"]["text"], "");
    let text = fake.state["rounds:mixed"].1["notification"]["text"]
        .as_str()
        .unwrap();
    assert!(text.contains("降智 · gpt-6.1-sol → gpt-6-luna（85.0%）"));
    assert!(!text.contains("route") && !text.contains("gpt-6.2-sol"));
    assert!(!text.contains("low") && !text.contains("unknown"));
    let text = fake.state["rounds:recovery"].1["notification"]["text"]
        .as_str()
        .unwrap();
    assert!(text.contains("back：恢复一致"));
    assert!(!text.contains("route"));
    assert!(!text.contains("low"));
    let outcomes = &fake.state["inspections:catalog"].1["plans"][0]["outcomes"];
    assert_eq!(outcomes, &json!({"luna":"degraded"}));

    let retry_body =
        |version, rid| json!({"id":id,"action":"retry","expectedVersion":version,"roundId":rid});
    let version = fake.state["inspections:catalog"].0;
    let (status, _) = peer
        .api(
            "POST",
            "api/inspection/action",
            Some(retry_body(version, "no_alert")),
            |m, p, b| fake.callback(m, p, b),
        )
        .await;
    assert_eq!(status, 400);
    fake.state.get_mut("rounds:mixed").unwrap().1["notification"]["status"] = json!("unknown");
    let (status, _) = peer
        .api(
            "POST",
            "api/inspection/action",
            Some(retry_body(version, "mixed")),
            |m, p, b| fake.callback(m, p, b),
        )
        .await;
    assert_eq!(status, 200);
    maintain(&mut peer, &mut fake).await;
    let notification = &fake.state["rounds:mixed"].1["notification"];
    assert_eq!(notification["attempts"], 1);
    assert_eq!(notification["status"], "failed");
    assert!(notification["text"].as_str().unwrap().contains("降智"));
    assert!(!notification["text"].as_str().unwrap().contains("route"));
    assert_eq!(fake.executions, 0);
}

#[tokio::test]
async fn versioned_baselines_and_retries_require_evidence_of_degradation() {
    let mut fake = FakeHost::default();
    let mut peer = Peer::start().await;
    let id = create_plan(&mut peer, &mut fake).await;
    drop(peer);

    let plan = &mut fake.state.get_mut("inspections:catalog").unwrap().1["plans"][0];
    plan["notify"] = json!(true);
    plan["outcomes"] = json!({
        "luna":"mismatch", "route":"mismatch", "lost":"mismatch", "other":"mismatch",
        "known":"degraded", "explicit":"routed", "low":"mismatch"
    });
    plan["rounds"] = json!(["first", "other", "route", "recovery", "saved"]);
    let entry = |name: &str, model: &str, status: &str| {
        json!({
            "accountId":name,"name":name,"recordId":name,"status":status,
            "identifiedModel":model,"probability":0.90,"recovered":status=="consistent"
        })
    };
    let first =
        ["luna", "route", "back", "reset"].map(|name| entry(name, "gpt-6-luna", "degraded"));
    let mut saved = entry("expired", "gpt-6-astra", "consistent");
    saved["recoveredFrom"] = json!("degraded");
    for (rid, entries, delivery) in [
        ("first", json!(first), "sent"),
        (
            "other",
            json!([entry("other", "gpt-6-luna", "degraded")]),
            "sent",
        ),
        (
            "route",
            json!([
                entry("route", "gpt-6.2-sol", "routed"),
                entry("low", "gpt-6-luna", "gray")
            ]),
            "sending",
        ),
        (
            "recovery",
            json!([
                entry("route", "gpt-6-astra", "consistent"),
                entry("back", "gpt-6-astra", "consistent"),
                entry("lost", "gpt-6-astra", "consistent")
            ]),
            "pending",
        ),
        ("saved", json!([saved]), "failed"),
    ] {
        let mut round = json!({
            "id":rid,"planId":id,"planName":"history","model":"gpt-6.1-sol","ruleVersion":3,
            "trigger":"manual","startedAt":1,"finishedAt":2,"status":"completed","groupIds":[],
            "entries":entries,"notification":{"status":delivery,"attempts":1,
                "next_at":9999999999i64,"error":null,"text":"old"}
        });
        if rid == "route" {
            round["ruleVersion"] = json!(2);
            round["entries"][0]["probability"] = json!(0.95);
        }
        if rid == "other" {
            round["reasoningEffort"] = json!("max");
        }
        fake.state.insert(format!("rounds:{rid}"), (1, round));
    }
    let mut peer = Peer::configured(
        json!({"telegramEnabled":true,"telegramChatId":"1","telegramBotToken":"bad token"}),
    )
    .await;
    let (status, snapshot) = peer
        .api("GET", "api/inspection", None, |m, p, b| {
            fake.callback(m, p, b)
        })
        .await;
    assert_eq!(status, 200, "{snapshot}");
    let rounds = snapshot["rounds"].as_array().unwrap();
    let find = |id: &str| rounds.iter().find(|r| r["id"] == id).unwrap();
    assert_eq!(find("route")["notification"]["status"], "unknown");
    assert_eq!(find("route")["canRetry"], false);
    assert_eq!(find("saved")["canRetry"], true);
    assert_eq!(fake.state["rounds:first"].1["notification"]["text"], "old");
    let text = fake.state["rounds:recovery"].1["notification"]["text"]
        .as_str()
        .unwrap();
    assert!(text.contains("back：恢复一致"));
    assert!(!text.contains("route") && !text.contains("lost"));
    assert_eq!(
        fake.state["inspections:catalog"].1["plans"][0]["outcomes"],
        json!({"luna":"degraded","known":"degraded"})
    );
    for (rid, expected) in [("route", 400), ("saved", 200)] {
        let retry = json!({"id":id,"action":"retry","expectedVersion":fake.state["inspections:catalog"].0,"roundId":rid});
        let (status, _) = peer
            .api("POST", "api/inspection/action", Some(retry), |m, p, b| {
                fake.callback(m, p, b)
            })
            .await;
        assert_eq!(status, expected);
    }
    assert!(
        fake.state["rounds:saved"].1["notification"]["text"]
            .as_str()
            .unwrap()
            .contains("expired：恢复一致")
    );
    assert_eq!(fake.executions, 0);
}

#[tokio::test]
async fn manual_preferences_persist_without_running_and_reject_stale_or_invalid_writes() {
    let mut host = FakeHost::default();
    let mut peer = Peer::start().await;
    let (_, snapshot) = peer
        .api("GET", "api/snapshot", None, |m, p, b| {
            host.callback(m, p, b)
        })
        .await;
    let initial = &snapshot["manualPreferences"];
    assert_eq!(
        initial["choices"],
        json!({"groupId":"","clientKeyId":"","model":"","concurrency":1})
    );
    assert!(initial["version"].is_null() && host.state.is_empty());

    let choices = json!({"groupId":"test-group","clientKeyId":"test-key","model":"gpt-6.2-sol","concurrency":2});
    let save = json!({"expectedVersion":null,"choices":choices});
    let (status, response) = peer
        .api(
            "POST",
            "api/manual-preferences",
            Some(save.clone()),
            |m, p, b| host.callback(m, p, b),
        )
        .await;
    assert_eq!(status, 200);
    let version = response["version"].as_u64().unwrap();
    drop(peer);
    let mut peer = Peer::start().await;
    let (_, snapshot) = peer
        .api("GET", "api/snapshot", None, |m, p, b| {
            host.callback(m, p, b)
        })
        .await;
    assert_eq!(
        snapshot["manualPreferences"],
        json!({"choices":choices,"version":version})
    );
    // 回复丢失后的同值重试保持原版本；旧页面不同值写入返回冲突。
    let (status, retry) = peer
        .api(
            "POST",
            "api/manual-preferences",
            Some(save.clone()),
            |m, p, b| host.callback(m, p, b),
        )
        .await;
    assert_eq!((status, retry), (200, response));
    let mut stale = save;
    stale["choices"]["model"] = json!("gpt-6.1-sol");
    let (status, _) = peer
        .api("POST", "api/manual-preferences", Some(stale), |m, p, b| {
            host.callback(m, p, b)
        })
        .await;
    assert_eq!(status, 409);
    for (field, value) in [
        ("groupId", json!("gone")),
        ("clientKeyId", json!("unknown")),
        ("concurrency", json!(4)),
    ] {
        let mut invalid = json!({"expectedVersion":version,"choices":choices});
        invalid["choices"][field] = value;
        let (status, _) = peer
            .api(
                "POST",
                "api/manual-preferences",
                Some(invalid),
                |m, p, b| host.callback(m, p, b),
            )
            .await;
        assert_eq!(status, 400);
    }
    assert_eq!(host.state.len(), 1);
    assert_eq!(host.state["inspections:manual-preferences"].1, choices);
    assert_eq!(host.executions, 0);
}

#[tokio::test]
async fn explicit_effort_is_frozen_for_every_challenge_and_retry() {
    let mut peer = Peer::start().await;
    let mut fake = FakeHost {
        allowed: true,
        transient_failures: 1,
        ..Default::default()
    };
    for effort in ["low", "medium", "high", "xhigh", "max"] {
        let mut body = run("test-group");
        body["reasoningEffort"] = json!(effort);
        let (status, _) = peer
            .api("POST", "api/run", Some(body), |m, p, b| {
                fake.callback(m, p, b)
            })
            .await;
        assert_eq!(status, 200);
        let before = fake.executions;
        fake.expected_effort = Some(effort.into());
        maintain(&mut peer, &mut fake).await;
        assert_eq!(
            fake.executions - before,
            if effort == "low" { 4 } else { 3 }
        );
        let history = fake.state["history:test-account"].1["records"]
            .as_array()
            .unwrap();
        let record = history.last().unwrap();
        assert_eq!(record["reasoning_effort"], effort);
        let (status, detail) = peer
            .api(
                "POST",
                "api/record",
                Some(json!({"accountId":"test-account","id":record["id"]})),
                |m, p, b| fake.callback(m, p, b),
            )
            .await;
        assert_eq!(status, 200);
        assert_eq!(detail["reasoning_effort"], effort);
        assert_eq!(detail["status"], "completed");
    }
}

#[tokio::test]
async fn effort_preference_uses_its_own_version_and_rejects_unknown_levels() {
    let mut peer = Peer::start().await;
    let mut fake = FakeHost::default();
    let prefs = json!({"groupId":"","clientKeyId":"","model":"","concurrency":2});
    let (status, _) = peer
        .api(
            "POST",
            "api/manual-preferences",
            Some(json!({"choices":prefs,"expectedVersion":null})),
            |m, p, b| fake.callback(m, p, b),
        )
        .await;
    assert_eq!(status, 200);
    let old = fake.state["inspections:manual-preferences"].clone();
    let save = json!({"choice":{"reasoningEffort":"high"},"expectedVersion":null});
    let (status, result) = peer
        .api(
            "POST",
            "api/manual-reasoning-effort",
            Some(save),
            |m, p, b| fake.callback(m, p, b),
        )
        .await;
    assert_eq!(status, 200);
    let version = result["version"].clone();
    let stale = json!({"choice":{"reasoningEffort":"low"},"expectedVersion":null});
    assert_eq!(
        peer.api(
            "POST",
            "api/manual-reasoning-effort",
            Some(stale),
            |m, p, b| fake.callback(m, p, b)
        )
        .await
        .0,
        409
    );
    let (_, snap) = peer
        .api("GET", "api/snapshot", None, |m, p, b| {
            fake.callback(m, p, b)
        })
        .await;
    assert_eq!(
        snap["manualReasoningEffort"],
        json!({"choice":{"reasoningEffort":"high"},"version":version})
    );
    assert_eq!(fake.state["inspections:manual-preferences"], old);
    let mut bad_run = run("test-group");
    bad_run["reasoningEffort"] = json!("ultra");
    let bad_plan = json!({"name":"无效","clientKeyId":"test-key","model":"gpt-6.1-sol","intervalHours":1,"concurrency":1,"notify":false,"reasoningEffort":"ultra"});
    for (route, body) in [
        ("api/run", bad_run),
        ("api/inspection/save", bad_plan),
        (
            "api/manual-reasoning-effort",
            json!({"choice":{"reasoningEffort":"ultra"},"expectedVersion":version}),
        ),
    ] {
        assert_eq!(
            peer.api("POST", route, Some(body), |m, p, b| fake.callback(m, p, b))
                .await
                .0,
            400
        );
    }
    assert_eq!(fake.executions, 0);
    assert_eq!(fake.state.len(), 2);
    let clear = json!({"choice":{"reasoningEffort":null},"expectedVersion":version});
    assert_eq!(
        peer.api(
            "POST",
            "api/manual-reasoning-effort",
            Some(clear),
            |m, p, b| fake.callback(m, p, b)
        )
        .await
        .0,
        200
    );
    assert_eq!(
        fake.state["inspections:manual-reasoning-effort"].1,
        json!({"reasoningEffort":null})
    );
}

#[tokio::test]
async fn history_migration_keeps_every_key_only_for_the_supported_transition() {
    use gateway_plugin_sdk::Message;

    let mut peer = Peer::start().await;
    for (namespace, from, to, supported) in [
        ("history", 1, 2, true),
        ("records", 1, 2, false),
        ("history", 2, 1, false),
    ] {
        let batch = json!({
            "namespace": namespace, "from_schema_version": from, "to_schema_version": to,
            "records": [
                {"key": "a", "version": 3, "value": {"records": [{"old_field": 1}]}},
                {"key": "b", "version": 7, "value": {"records": []}}
            ]
        });
        let frame = peer
            .call_with(
                "plugin.state.migrate",
                Stage::Configuration,
                json!({}),
                serde_json::to_vec(&batch).unwrap(),
                |_, _, _| panic!("历史迁移不需要宿主回调"),
            )
            .await;
        if supported {
            assert!(matches!(frame.message, Message::Result { .. }));
            assert_eq!(
                serde_json::from_slice::<Value>(&frame.payload).unwrap(),
                json!({
                    "changes": [{"action": "keep", "key": "a"}, {"action": "keep", "key": "b"}]
                })
            );
        } else {
            assert!(matches!(frame.message, Message::Error { .. }));
        }
    }
}

#[tokio::test]
async fn executable_requires_rpc_v9_and_publishes_budgets() {
    use gateway_plugin_sdk::{
        Frame, Message,
        client::{read_frame, write_frame},
    };
    use std::{process::Stdio, time::Duration};
    use tokio::{process::Command, time::timeout};

    for protocol in [7, 9] {
        let mut process = Command::new(env!("CARGO_BIN_EXE_cprs-plugin-codex-fingerprint"))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .spawn()
            .unwrap();
        let mut input = process.stdin.take().unwrap();
        let mut output = process.stdout.take().unwrap();
        timeout(Duration::from_secs(10), async {
            write_frame(&mut input, &support::hello(protocol, json!({})))
                .await
                .unwrap();
            if protocol == 9 {
                let Message::Ready {
                    protocol_version,
                    incarnation,
                    call_budgets,
                } = read_frame(&mut output).await.unwrap().message
                else {
                    panic!("未收到 Ready")
                };
                assert_eq!(protocol_version, 9);
                assert_eq!(incarnation, "test-session");
                assert_eq!(call_budgets[&Stage::Management], 120_000);
                assert_eq!(call_budgets[&Stage::Maintenance], 7_200_000);
                write_frame(&mut input, &Frame::control(Message::Shutdown))
                    .await
                    .unwrap();
            }
            assert_eq!(process.wait().await.unwrap().success(), protocol == 9);
        })
        .await
        .expect("插件握手或退出超时");
    }
}

#[tokio::test]
async fn directory_preserves_auth_headers_and_limits_total_body_across_chunks() {
    let mut peer = Peer::start().await;
    let mut fake = FakeHost::default();
    let auth = json!({"name":"authorization","value":"AP8="});
    for total in [1024 * 1024, 1024 * 1024 + 1] {
        let mut reads = 0;
        let mut requests = 0;
        let mut offset = 0;
        let request = json!({
            "method":"GET", "path":"api/snapshot", "query":"",
            "headers":[auth, {"name":"x-ignore","value":"YQ=="}]
        });
        let reply = peer
            .call_with(
                "management.handle",
                Stage::Management,
                request,
                vec![],
                |method, params, payload| {
                    if method == "host.http.dispatch" {
                        assert_eq!(params["headers"], json!([auth]));
                        requests += 1;
                        offset = 0;
                        let response = fake.callback(method, params, payload)?;
                        fake.body.resize(total, b' ');
                        return Ok(response);
                    }
                    if method == "host.http.body_read" {
                        assert_eq!(params["maximum_bytes"], 256 * 1024);
                        reads += 1;
                        let end = (offset + 256 * 1024).min(total);
                        let data = fake.body[offset..end].to_vec();
                        offset = end;
                        return Ok((json!({"eof":data.is_empty(),"trailers":null}), data));
                    }
                    fake.callback(method, params, payload)
                },
            )
            .await;
        if total == 1024 * 1024 {
            assert_eq!(support::result(&reply)["status"], 200);
            assert_eq!((requests, reads), (2, 10));
        } else {
            assert_eq!(support::result(&reply)["status"], 502);
            assert_eq!((requests, reads), (1, 5));
        }
    }
}

#[tokio::test]
async fn capacity_during_stream_read_closes_each_stream_without_resubmission() {
    let mut peer = Peer::start().await;
    let mut fake = FakeHost {
        allowed: true,
        ..FakeHost::default()
    };
    let (status, _) = peer
        .api("POST", "api/run", Some(run("test-group")), |m, p, b| {
            fake.callback(m, p, b)
        })
        .await;
    assert_eq!(status, 200);
    let mut reads = HashMap::new();
    peer.call_with(
        "plugin.reconcile",
        Stage::Maintenance,
        json!({}),
        vec![],
        |method, params, payload| {
            if method == "host.model.stream_read" {
                let stream = params["stream"].as_str().unwrap().to_owned();
                let count = reads.entry(stream).or_insert(0);
                *count += 1;
                if *count == 1 {
                    let batch = ModelEventBatch {
                        events: vec![ExecutionEvent::canonical(CanonicalEvent::TextDelta {
                            index: 0,
                            text: "123".into(),
                        })],
                    };
                    return Ok((json!({"events":1,"end":false}), batch.encode().unwrap()));
                }
                return Err(PluginFault::new(ErrorCode::Capacity, "容量不足"));
            }
            fake.callback(method, params, payload)
        },
    )
    .await;
    assert_eq!(fake.executions, 3);
    assert_eq!(fake.closes, 3);
    assert_eq!(reads.len(), 3);
    assert!(reads.values().all(|&n| n == 2));
    assert_eq!(
        fake.state["history:test-account"].1["records"][0]["status"],
        "failed"
    );
}

#[tokio::test]
async fn directory_reads_second_page_for_accounts_and_groups() {
    let mut peer = Peer::start().await;
    let mut fake = FakeHost::default();
    let mut pages = Vec::new();
    let (status, snapshot) = peer
        .api("GET", "api/snapshot", None, |method, params, payload| {
            let reply = fake.callback(method, params, payload)?;
            if method == "host.http.dispatch" {
                let uri = params["uri"].as_str().unwrap();
                let page = uri.split("page=").nth(1).unwrap();
                pages.push(page.to_owned());
                let indices = match page {
                    "1&pageSize=200" => 0..200,
                    "2&pageSize=200" => 200..201,
                    _ => panic!("意外的目录页 {page}"),
                };
                let items: Vec<_> = indices
                    .map(|index| {
                        json!({
                            "id": format!("id-{index}"),
                            "name": format!("name-{index}"),
                            "groups": [],
                            "enabled": true,
                        })
                    })
                    .collect();
                fake.body = serde_json::to_vec(&json!({"data":{"items":items}})).unwrap();
            }
            Ok(reply)
        })
        .await;
    assert_eq!(status, 200);
    assert_eq!(pages.len(), 4);
    for key in ["accounts", "groups"] {
        assert_eq!(snapshot[key].as_array().unwrap().len(), 201);
        assert_eq!(snapshot[key][200]["id"], "id-200");
    }
}

#[tokio::test(start_paused = true)]
async fn model_timeout_stops_after_three_attempts_and_releases_streams() {
    let mut peer = Peer::start().await;
    let mut fake = FakeHost {
        allowed: true,
        ..Default::default()
    };
    let (status, _) = peer
        .api(
            "POST",
            "api/run",
            Some(run("test-group")),
            |method, params, payload| fake.callback(method, params, payload),
        )
        .await;
    assert_eq!(status, 200);
    peer.call_with(
        "plugin.reconcile",
        Stage::Maintenance,
        json!({}),
        Vec::new(),
        |method, params, payload| {
            if method == "host.model.stream_read" {
                return Err(PluginFault::new(ErrorCode::Timeout, "读取模型流超时"));
            }
            fake.callback(method, params, payload)
        },
    )
    .await;
    assert_eq!(fake.executions, 9);
    assert_eq!(fake.closes, 9);
    let record = &fake.state["history:test-account"].1["records"][0];
    assert_eq!(record["status"], "failed");
    let (status, detail) = peer
        .api(
            "POST",
            "api/record",
            Some(json!({"accountId":"test-account","id":record["id"]})),
            |method, params, payload| fake.callback(method, params, payload),
        )
        .await;
    assert_eq!(status, 200);
    for sample in detail["samples"].as_array().unwrap() {
        assert_eq!(sample["attempts"], 3);
    }
}

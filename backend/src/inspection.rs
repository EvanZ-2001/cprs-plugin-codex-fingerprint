//! 按Key显式分组动态巡检；先持久化轮次再入队，重启不补跑。
use crate::{
    api, detector, host,
    jobs::{Jobs, inspection_record_id},
    model::ReasoningEffort,
    storage::{self, Assessment, GrayReason, InspectionOrigin, RULE_VERSION, Record, Verdict},
    telegram::{Notification, Telegram},
};
use gateway_plugin_sdk::{
    ErrorCode, PluginFault,
    call::data::{AccessQuery, AccountFactsQuery, ClientKeyFactsQuery},
    client::HostClient,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, HashSet},
    sync::atomic::{AtomicBool, Ordering},
};
use tokio::sync::Mutex;

const MAX_PLANS: usize = 20;
const KEEP_ROUNDS: usize = 20;
const MAX_ACCOUNTS: usize = 200;

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Plan {
    pub id: String,
    pub name: String,
    pub client_key_id: String,
    pub model: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning_effort: Option<ReasoningEffort>,
    pub interval_hours: u32,
    pub concurrency: usize,
    pub notify: bool,
    pub enabled: bool,
    pub next_at: i64,
    pub paused_reason: Option<String>,
    pub active_round: Option<String>,
    pub rounds: Vec<String>,
    pub outcomes: BTreeMap<String, String>,
    // 判定规则版本与通知策略独立，旧版带版本的基线也可能使用 mismatch。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outcome_rule_version: Option<u8>,
}
#[derive(Default, Serialize, Deserialize)]
pub struct Catalog {
    pub plans: Vec<Plan>,
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Round {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rule_version: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reference_covered: Option<bool>,
    pub plan_id: String,
    pub plan_name: String,
    pub model: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning_effort: Option<ReasoningEffort>,
    pub trigger: String,
    pub started_at: i64,
    pub finished_at: Option<i64>,
    pub status: String,
    pub group_ids: Vec<String>,
    pub entries: Vec<Entry>,
    pub error: Option<String>,
    pub notification: Notification,
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Entry {
    pub account_id: String,
    pub name: String,
    pub record_id: String,
    pub status: String,
    pub prediction: Option<String>,
    pub probability: Option<f64>,
    pub error: Option<String>,
    pub recovered: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recovered_from: Option<Verdict>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<GrayReason>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub identified_model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub used_outputs: Option<usize>,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Save {
    pub id: Option<String>,
    pub expected_version: Option<u64>,
    pub name: String,
    pub client_key_id: String,
    pub model: String,
    pub reasoning_effort: Option<ReasoningEffort>,
    pub interval_hours: u32,
    pub concurrency: usize,
    pub notify: bool,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Action {
    pub id: String,
    pub action: String,
    pub expected_version: Option<u64>,
    pub round_id: Option<String>,
}

pub struct Inspector {
    lock: Mutex<()>,
    initialized: AtomicBool,
    pub telegram: Telegram,
}
impl Inspector {
    pub fn new(configuration: Value) -> Self {
        Self {
            lock: Mutex::new(()),
            initialized: AtomicBool::new(false),
            telegram: Telegram::new(configuration),
        }
    }
    async fn load(&self, h: &HostClient) -> Result<(Catalog, Option<u64>), PluginFault> {
        storage::json_load(h, "inspections", "catalog").await
    }
    async fn put(&self, h: &HostClient, c: &Catalog, v: Option<u64>) -> Result<(), PluginFault> {
        let (current, actual) = self.load(h).await?;
        version(actual, v)?;
        if serde_json::to_value(&current).map_err(|_| host::invalid())?
            == serde_json::to_value(c).map_err(|_| host::invalid())?
        {
            return Ok(());
        }
        storage::json_put(h, "inspections", "catalog", c, v)
            .await
            .map(|_| ())
    }
    // 在首个管理或维护调用内恢复，避免新建计划被误当成上次进程的任务。
    async fn initialize(&self, h: &HostClient) -> Result<(), PluginFault> {
        if self.initialized.load(Ordering::Acquire) {
            return Ok(());
        }
        let (mut c, v) = self.load(h).await?;
        let now = now();
        for p in &mut c.plans {
            if p.enabled && p.next_at <= now {
                p.next_at = advance(p.next_at, now, p.interval_hours);
            }
            let has_mismatch = p.outcomes.values().any(|value| value == "mismatch");
            let mut evidence = HashSet::new();
            for id in &p.rounds {
                let (mut r, rv): (Round, _) = storage::json_load(h, "rounds", id).await?;
                if r.id.is_empty() {
                    continue;
                }
                let mut changed = false;
                if r.status == "running" || r.status == "stopping" {
                    r.status = "interrupted".into();
                    r.finished_at = Some(now);
                    r.error = Some("插件重启或配置更新中断本轮，未自动重跑".into());
                    for e in &mut r.entries {
                        if e.status == "queued" {
                            e.status = "interrupted".into();
                            e.error = r.error.clone();
                        }
                    }
                    r.notification = self.notification(h, p, &r).await?;
                    changed = true;
                }
                if r.notification.status == "pending" {
                    match self.notification_text(h, p, &r).await? {
                        Some(text) if text != r.notification.text => {
                            r.notification.text = text;
                            changed = true;
                        }
                        None => {
                            r.notification = Notification::not_needed();
                            changed = true;
                        }
                        _ => {}
                    }
                }
                if r.notification.status == "sending" {
                    r.notification
                        .apply(crate::telegram::Delivery::Unknown, now);
                    changed = true;
                }
                if changed {
                    storage::json_put(h, "rounds", id, &r, rv).await?;
                }
                if has_mismatch
                    && r.plan_id == p.id
                    && r.model == p.model
                    && r.reasoning_effort == p.reasoning_effort
                {
                    r.track_abnormal(&mut evidence);
                }
            }
            // 仅核实仍存在的旧基线，避免从历史复活已经清除的状态。
            p.outcomes.retain(|account, value| match value.as_str() {
                "mismatch" if evidence.contains(account) => {
                    *value = "degraded".into();
                    true
                }
                "mismatch" | "routed" => false,
                _ => true,
            });
            p.outcome_rule_version.get_or_insert(RULE_VERSION);
            p.active_round = None;
        }
        if !c.plans.is_empty() {
            self.put(h, &c, v).await?;
        }
        self.initialized.store(true, Ordering::Release);
        Ok(())
    }
    pub async fn snapshot(&self, h: &HostClient) -> Result<Value, PluginFault> {
        let _lock = self.lock.lock().await;
        self.initialize(h).await?;
        let (c, v) = self.load(h).await?;
        let mut rounds = Vec::new();
        for p in &c.plans {
            for id in p.rounds.iter().rev() {
                let (mut r, _): (Round, _) = storage::json_load(h, "rounds", id).await?;
                let retryable = matches!(r.notification.status.as_str(), "failed" | "unknown")
                    && self.notification_text(h, p, &r).await?.is_some();
                r.notification.text.clear();
                let mut item = json!(r);
                item["canRetry"] = json!(retryable);
                rounds.push(item);
            }
        }
        let mut scopes = BTreeMap::new();
        for p in &c.plans {
            if !scopes.contains_key(&p.client_key_id) {
                let scope = match check_scope(h, &p.client_key_id, None).await {
                    Ok(ids) => json!({"groupIds": ids, "error": null}),
                    Err(_) => json!({"groupIds": [], "error": "Key不可用或没有显式分组"}),
                };
                scopes.insert(p.client_key_id.clone(), scope);
            }
        }
        Ok(
            json!({"plans":c.plans,"rounds":rounds,"version":v,"telegram":self.telegram.status(),"keyScopes":scopes}),
        )
    }
    pub async fn save(&self, h: &HostClient, req: Save) -> Result<Value, PluginFault> {
        if req.name.trim().is_empty()
            || req.name.chars().count() > 80
            || req.name.chars().any(char::is_control)
            || !(1..=720).contains(&req.interval_hours)
            || !api::valid_run(&req.model, req.concurrency, &["validate".into()])
        {
            return Err(invalid("名称1–80字，间隔1–720小时，每账号并发1–3"));
        }
        check_scope(h, &req.client_key_id, None).await?;
        let _lock = self.lock.lock().await;
        self.initialize(h).await?;
        let (mut c, v) = self.load(h).await?;
        version(v, req.expected_version)?;
        let id = if let Some(id) = req.id {
            let p = c
                .plans
                .iter_mut()
                .find(|p| p.id == id)
                .ok_or_else(|| invalid("计划不存在"))?;
            if p.active_round.is_some() {
                return Err(conflict("请先停止本轮再编辑计划"));
            }
            let scope_changed = p.client_key_id != req.client_key_id || p.model != req.model.trim();
            let effort_changed = p.reasoning_effort != req.reasoning_effort;
            let reschedule = scope_changed
                || p.interval_hours != req.interval_hours
                || p.name != req.name.trim()
                || p.concurrency != req.concurrency
                || p.notify != req.notify;
            p.reasoning_effort = req.reasoning_effort;
            p.name = req.name.trim().into();
            p.client_key_id = req.client_key_id;
            p.model = req.model.trim().into();
            p.interval_hours = req.interval_hours;
            p.concurrency = req.concurrency;
            p.notify = req.notify;
            if scope_changed || effort_changed {
                p.outcomes.clear();
            }
            if p.enabled && reschedule {
                p.next_at = now() + i64::from(p.interval_hours) * 3600;
            }
            p.paused_reason = None;
            id
        } else {
            if c.plans.len() >= MAX_PLANS {
                return Err(invalid("最多20个巡检计划"));
            }
            let id = uuid::Uuid::now_v7().to_string();
            c.plans.push(Plan {
                id: id.clone(),
                name: req.name.trim().into(),
                client_key_id: req.client_key_id,
                model: req.model.trim().into(),
                reasoning_effort: req.reasoning_effort,
                interval_hours: req.interval_hours,
                concurrency: req.concurrency,
                notify: req.notify,
                enabled: false,
                next_at: 0,
                paused_reason: None,
                active_round: None,
                rounds: Vec::new(),
                outcomes: BTreeMap::new(),
                outcome_rule_version: Some(RULE_VERSION),
            });
            id
        };
        self.put(h, &c, v).await?;
        Ok(json!({"id":id}))
    }
    pub async fn action(
        &self,
        h: &HostClient,
        jobs: &Jobs,
        req: Action,
    ) -> Result<Value, PluginFault> {
        let _lock = self.lock.lock().await;
        self.initialize(h).await?;
        let (mut c, v) = self.load(h).await?;
        version(v, req.expected_version)?;
        let p = c
            .plans
            .iter_mut()
            .find(|p| p.id == req.id)
            .ok_or_else(|| invalid("计划不存在"))?;
        match req.action.as_str() {
            "enable" => {
                check_scope(h, &p.client_key_id, None).await?;
                p.enabled = true;
                p.next_at = now() + i64::from(p.interval_hours) * 3600;
                p.paused_reason = None;
            }
            "pause" => {
                p.enabled = false;
            }
            "stop" => {
                if let Some(id) = &p.active_round {
                    let (mut r, rv): (Round, _) = storage::json_load(h, "rounds", id).await?;
                    jobs.cancel_round(id).await;
                    r.status = "stopping".into();
                    storage::json_put(h, "rounds", id, &r, rv).await?;
                }
            }
            "run" => {
                if p.active_round.is_some() {
                    return Err(conflict("该计划已有一轮正在执行"));
                }
                let r = self.prepare(h, jobs, p, "manual").await?;
                let id = r.id.clone();
                p.active_round = Some(id.clone());
                p.rounds.push(id);
                self.put(h, &c, v).await?;
                self.enqueue(
                    h,
                    jobs,
                    &r,
                    c.plans.iter().find(|p| p.id == req.id).unwrap(),
                )
                .await?;
                return Ok(json!({"started":true,"roundId":r.id}));
            }
            "retry" => {
                let id = req.round_id.ok_or_else(|| invalid("请选择轮次"))?;
                if !p.rounds.contains(&id) {
                    return Err(invalid("轮次不存在"));
                }
                let (mut r, rv): (Round, _) = storage::json_load(h, "rounds", &id).await?;
                if !["failed", "unknown"].contains(&r.notification.status.as_str()) {
                    return Err(invalid("该通知无需重试"));
                }
                let text = self
                    .notification_text(h, p, &r)
                    .await?
                    .ok_or_else(|| invalid("本轮没有可重试的通知或通知开关已关闭"))?;
                r.notification = Notification::pending(text);
                storage::json_put(h, "rounds", &id, &r, rv).await?;
            }
            "delete" => {
                if p.active_round.is_some() {
                    return Err(conflict("请先停止本轮"));
                }
                let ids = p.rounds.clone();
                c.plans.retain(|p| p.id != req.id);
                self.put(h, &c, v).await?;
                for id in ids {
                    storage::json_delete(h, "rounds", &id).await?;
                }
                return Ok(json!({"deleted":true}));
            }
            _ => return Err(invalid("未知计划操作")),
        }
        // 保存版本使多个页面上的重复操作得到明确冲突。
        self.prune(h, &mut c).await?;
        self.put(h, &c, v).await?;
        Ok(json!({"ok":true}))
    }
    async fn prepare(
        &self,
        h: &HostClient,
        jobs: &Jobs,
        p: &Plan,
        trigger: &str,
    ) -> Result<Round, PluginFault> {
        let group_ids = check_scope(h, &p.client_key_id, None).await?;
        let mut cursor = None;
        let mut accounts = Vec::new();
        let mut seen = HashSet::new();
        loop {
            let page = h
                .account_facts(AccountFactsQuery {
                    provider_id: Some("openai".into()),
                    cursor: cursor.clone(),
                    limit: 200,
                })
                .await?;
            for a in page.accounts {
                if seen.insert(a.account_id.clone()) {
                    accounts.push(a);
                }
            }
            if page.next_cursor.is_none() {
                break;
            }
            if cursor == page.next_cursor || seen.len() > 10000 {
                return Err(invalid("账号目录分页异常或超过10000项"));
            }
            cursor = page.next_cursor;
        }
        let mut eligible = Vec::new();
        for chunk in accounts.chunks(200) {
            let access = h
                .check_access(AccessQuery {
                    client_key_id: p.client_key_id.clone(),
                    account_ids: chunk.iter().map(|a| a.account_id.clone()).collect(),
                    upstream_model: None,
                })
                .await?;
            if access.accounts.len() != chunk.len() {
                return Err(host::invalid());
            }
            for (a, b) in chunk.iter().zip(access.accounts) {
                if b.account_id != a.account_id {
                    return Err(host::invalid());
                }
                if b.allowed {
                    eligible.push(a);
                }
            }
        }
        if eligible.len() > MAX_ACCOUNTS {
            return Err(invalid("该Key范围超过200账号，请缩小绑定范围"));
        }
        let id = uuid::Uuid::now_v7().to_string();
        let active = jobs.active.lock().await;
        let entries = eligible
            .iter()
            .map(|a| Entry {
                account_id: a.account_id.clone(),
                name: a
                    .name
                    .chars()
                    .filter(|c| !c.is_control())
                    .take(100)
                    .collect(),
                record_id: inspection_record_id(&id, &a.account_id),
                status: if !a.enabled {
                    "disabled"
                } else if active.contains_key(&a.account_id) {
                    "busy"
                } else {
                    "queued"
                }
                .into(),
                prediction: None,
                probability: None,
                error: None,
                recovered: false,
                recovered_from: None,
                reason: None,
                identified_model: None,
                used_outputs: None,
            })
            .collect();
        drop(active);
        let r = Round {
            id: id.clone(),
            rule_version: Some(RULE_VERSION),
            plan_id: p.id.clone(),
            plan_name: p.name.clone(),
            model: p.model.clone(),
            reasoning_effort: p.reasoning_effort,
            reference_covered: Some(detector::covers(&p.model)),
            trigger: trigger.into(),
            started_at: now(),
            status: "running".into(),
            group_ids,
            entries,
            ..Round::default()
        };
        storage::json_put(h, "rounds", &id, &r, None).await?;
        Ok(r)
    }
    async fn enqueue(
        &self,
        h: &HostClient,
        jobs: &Jobs,
        r: &Round,
        p: &Plan,
    ) -> Result<(), PluginFault> {
        let (mut r, v): (Round, _) = storage::json_load(h, "rounds", &r.id).await?;
        for e in &mut r.entries {
            if e.status != "queued" {
                continue;
            }
            let origin = InspectionOrigin {
                plan_id: p.id.clone(),
                round_id: r.id.clone(),
                group_ids: r.group_ids.clone(),
            };
            match jobs
                .submit_inspection(
                    h,
                    e.account_id.clone(),
                    p.client_key_id.clone(),
                    r.model.clone(),
                    r.reasoning_effort,
                    p.concurrency,
                    Some(origin),
                )
                .await
            {
                Ok(true) => {}
                Ok(false) => e.status = "busy".into(),
                Err(_) => {
                    e.status = "failed".into();
                    e.error = Some("任务未能提交，未自动重跑".into());
                }
            }
        }
        storage::json_put(h, "rounds", &r.id, &r, v).await?;
        Ok(())
    }
    pub async fn tick(
        &self,
        h: &HostClient,
        jobs: &Jobs,
        start_due: bool,
    ) -> Result<(), PluginFault> {
        let _lock = self.lock.lock().await;
        self.initialize(h).await?;
        let (mut c, mut v) = self.load(h).await?;
        if c.plans.is_empty() {
            return Ok(());
        }
        for p in &mut c.plans {
            if let Some(id) = p.active_round.clone() {
                let (mut r, rv): (Round, _) = storage::json_load(h, "rounds", &id).await?;
                let active = jobs
                    .active
                    .lock()
                    .await
                    .iter()
                    .map(|(id, a)| (id.clone(), a.record_id.clone()))
                    .collect::<BTreeMap<_, _>>();
                let mut pending = false;
                for e in &mut r.entries {
                    if e.status != "queued" {
                        continue;
                    }
                    if active.get(&e.account_id) == Some(&e.record_id) {
                        pending = true;
                        continue;
                    }
                    let (history, _) = storage::load(h, &e.account_id).await?;
                    if let Some(record) = history.records.iter().find(|x| x.id == e.record_id) {
                        e.status = classify(record).into();
                        e.error = record.error.clone();
                        if let Some(a) = &record.attribution {
                            e.prediction =
                                (!a.prediction_name.is_empty()).then(|| a.prediction_name.clone());
                            e.probability = a.probability;
                            e.used_outputs = Some(a.used_outputs);
                        }
                        if let Some(result) = &record.assessment {
                            e.reason = result.reason;
                            e.identified_model.clone_from(&result.model);
                        }
                    } else {
                        e.status = "interrupted".into();
                        e.error = Some("记录缺失，本轮未自动重跑".into());
                    }
                    e.recovered = e.status == "consistent"
                        && p.outcomes
                            .get(&e.account_id)
                            .is_some_and(|s| s == "degraded");
                    e.recovered_from = e.recovered.then_some(Verdict::Degraded);
                }
                if !pending {
                    r.status = if r.status == "stopping" {
                        "cancelled"
                    } else {
                        "completed"
                    }
                    .into();
                    r.finished_at = Some(now());
                    let current = r
                        .entries
                        .iter()
                        .map(|e| e.account_id.clone())
                        .collect::<HashSet<_>>();
                    p.outcomes.retain(|id, _| current.contains(id));
                    for e in &r.entries {
                        match e.status.as_str() {
                            "consistent" | "degraded" => {
                                p.outcomes.insert(e.account_id.clone(), e.status.clone());
                            }
                            "routed" => {
                                p.outcomes.remove(&e.account_id);
                            }
                            _ => {}
                        }
                    }
                    r.notification = self.notification(h, p, &r).await?;
                    p.active_round = None;
                }
                storage::json_put(h, "rounds", &id, &r, rv).await?;
            }
        }
        self.prune(h, &mut c).await?;
        self.put(h, &c, v).await?;
        // 通知先保存sending，进程异常退出后不会重复自动发送。每次最多发送三条，避免阻塞管理接口。
        let mut sends_left = 3;
        for p in &c.plans {
            for id in &p.rounds {
                let (mut r, rv): (Round, _) = storage::json_load(h, "rounds", id).await?;
                if r.notification.status == "sending" {
                    r.notification
                        .apply(crate::telegram::Delivery::Unknown, now());
                    storage::json_put(h, "rounds", id, &r, rv).await?;
                    continue;
                }
                if sends_left > 0
                    && r.notification.status == "pending"
                    && r.notification.next_at <= now()
                {
                    let Some(text) = self.notification_text(h, p, &r).await? else {
                        r.notification = Notification::not_needed();
                        storage::json_put(h, "rounds", id, &r, rv).await?;
                        continue;
                    };
                    sends_left -= 1;
                    r.notification.text = text;
                    r.notification.status = "sending".into();
                    r.notification.attempts += 1;
                    let rv = storage::json_put(h, "rounds", id, &r, rv).await?;
                    let result = self.telegram.send(&r.notification.text).await;
                    r.notification.apply(result, now());
                    storage::json_put(h, "rounds", id, &r, Some(rv)).await?;
                }
            }
        }
        if !start_due {
            return Ok(());
        }
        (c, v) = self.load(h).await?;
        for index in 0..c.plans.len() {
            let p = &mut c.plans[index];
            if !p.enabled || p.next_at > now() {
                continue;
            }
            p.next_at = advance(p.next_at, now(), p.interval_hours);
            if p.active_round.is_some() {
                continue;
            }
            let r = match self.prepare(h, jobs, p, "scheduled").await {
                Ok(r) => r,
                Err(_) => {
                    p.enabled = false;
                    p.paused_reason =
                        Some("巡检无法启动：请检查Key启用状态、显式分组、权限及存储".into());
                    let id = uuid::Uuid::now_v7().to_string();
                    let r = Round {
                        id: id.clone(),
                        rule_version: Some(RULE_VERSION),
                        notification: Notification::not_needed(),
                        plan_id: p.id.clone(),
                        plan_name: p.name.clone(),
                        model: p.model.clone(),
                        reasoning_effort: p.reasoning_effort,
                        reference_covered: Some(detector::covers(&p.model)),
                        trigger: "scheduled".into(),
                        started_at: now(),
                        finished_at: Some(now()),
                        status: "paused".into(),
                        error: p.paused_reason.clone(),
                        ..Round::default()
                    };
                    storage::json_put(h, "rounds", &id, &r, None).await?;
                    p.rounds.push(id);
                    continue;
                }
            };
            p.active_round = Some(r.id.clone());
            p.rounds.push(r.id.clone());
            self.put(h, &c, v).await?;
            self.enqueue(h, jobs, &r, &c.plans[index]).await?;
            (c, v) = self.load(h).await?;
        }
        self.put(h, &c, v).await?;
        Ok(())
    }
    async fn notification(
        &self,
        h: &HostClient,
        p: &Plan,
        r: &Round,
    ) -> Result<Notification, PluginFault> {
        Ok(self
            .notification_text(h, p, r)
            .await?
            .map_or_else(Notification::not_needed, Notification::pending))
    }

    async fn notification_text(
        &self,
        h: &HostClient,
        p: &Plan,
        r: &Round,
    ) -> Result<Option<String>, PluginFault> {
        if !p.notify || !self.telegram.enabled() {
            return Ok(None);
        }
        // 旧版即使带有判定版本，恢复也可能来自路由。只认同一计划中可核实的降智。
        let mut previous = HashSet::new();
        if r.entries
            .iter()
            .any(|e| e.recovered && e.recovered_from.is_none())
        {
            for id in p.rounds.iter().take_while(|id| **id != r.id) {
                let (prior, _): (Round, _) = storage::json_load(h, "rounds", id).await?;
                if prior.plan_id == p.id
                    && prior.model == r.model
                    && prior.reasoning_effort == r.reasoning_effort
                {
                    prior.track_abnormal(&mut previous);
                }
            }
        }
        Ok(r.alert_summary(&previous))
    }

    async fn prune(&self, h: &HostClient, c: &mut Catalog) -> Result<(), PluginFault> {
        for p in &mut c.plans {
            while p.rounds.len() > KEEP_ROUNDS {
                let id = p.rounds.remove(0);
                storage::json_delete(h, "rounds", &id).await?;
            }
        }
        Ok(())
    }
}

pub async fn check_scope(
    h: &HostClient,
    key: &str,
    expected: Option<&[String]>,
) -> Result<Vec<String>, PluginFault> {
    let facts = h
        .key_facts(ClientKeyFactsQuery {
            client_key_id: key.into(),
        })
        .await?;
    if !facts.enabled || facts.group_ids.is_empty() {
        return Err(invalid("巡检Key必须启用并显式绑定至少一个分组"));
    }
    let mut ids = facts.group_ids;
    ids.sort();
    ids.dedup();
    if expected.is_some_and(|e| e != ids) {
        return Err(invalid(
            "本轮期间Key绑定变化，剩余任务停止；下一轮读取新绑定",
        ));
    }
    Ok(ids)
}
pub fn classify(r: &Record) -> &'static str {
    match r.status.as_str() {
        "queued" | "running" | "interrupted" => return "interrupted",
        "cancelled" => return "cancelled",
        "failed" => return "failed",
        "skipped" => return "skipped",
        "completed" | "partial" => {}
        _ => return "inconclusive",
    }
    if r.rule_version.is_some() {
        return r
            .assessment
            .as_ref()
            .map_or("inconclusive", |result| result.verdict.as_str());
    }
    let Some(a) = &r.attribution else {
        return "inconclusive";
    };
    if r.status != "completed"
        || a.used_outputs != 3
        || a.decision == "not_model"
        || a.prediction.is_empty()
    {
        return "inconclusive";
    }
    if detector::equivalent(&r.model, &a.prediction) {
        "consistent"
    } else {
        "mismatch"
    }
}
pub fn advance(previous: i64, now: i64, hours: u32) -> i64 {
    let step = i64::from(hours.max(1)) * 3600;
    if previous <= 0 {
        return now + step;
    }
    previous + ((now - previous).max(0) / step + 1) * step
}
pub fn now() -> i64 {
    chrono::Utc::now().timestamp()
}
fn version(actual: Option<u64>, expected: Option<u64>) -> Result<(), PluginFault> {
    if actual != expected {
        Err(conflict("计划已更新，请刷新后重试"))
    } else {
        Ok(())
    }
}
fn invalid(s: &str) -> PluginFault {
    PluginFault::new(ErrorCode::InvalidInput, s)
}
fn conflict(s: &str) -> PluginFault {
    PluginFault::new(ErrorCode::Conflict, s)
}
impl Round {
    // 旧轮次仅保存展示名；仅接受可明确映射到参考库模型的字段。
    fn scored_entry(&self, e: &Entry) -> Option<Assessment> {
        let candidate = if self.rule_version.is_some() {
            e.identified_model.as_deref()?
        } else {
            if !matches!(e.status.as_str(), "consistent" | "mismatch") {
                return None;
            }
            let name = e.prediction.as_deref()?;
            let id = if name == "gpt-6-astra/6.1-sol" {
                "gpt-6-astra"
            } else {
                name
            };
            if id.contains('/') || !detector::covers(id) {
                return None;
            }
            id
        };
        Assessment::from_candidate(
            &self.model,
            candidate,
            e.probability,
            self.rule_version.unwrap_or(1),
        )
    }

    fn track_abnormal(&self, degraded: &mut HashSet<String>) {
        for e in &self.entries {
            let Some(result) = self.scored_entry(e) else {
                continue;
            };
            match result.verdict {
                Verdict::Degraded => {
                    degraded.insert(e.account_id.clone());
                }
                Verdict::Consistent | Verdict::Routed => {
                    degraded.remove(&e.account_id);
                }
                Verdict::Gray => {}
            }
        }
    }

    fn alert_summary(&self, prior: &HashSet<String>) -> Option<String> {
        let mut text = format!(
            "指纹巡检 · {}\n请求模型：{}\n时间：{} UTC\n轮次：{}\n",
            self.plan_name,
            self.model,
            chrono::DateTime::from_timestamp(self.started_at, 0)
                .map(|d| d.format("%F %T").to_string())
                .unwrap_or_default(),
            self.id,
        );
        let mut needed = self.status == "interrupted";
        if needed {
            text.push_str("巡检中断\n");
        }
        for e in &self.entries {
            let event = if e.status == "interrupted" {
                "巡检中断".to_owned()
            } else {
                let Some(result) = self.scored_entry(e) else {
                    continue;
                };
                let Some(model) = result.model else { continue };
                let percent = e.probability? * 100.0;
                match result.verdict {
                    Verdict::Degraded => {
                        format!("降智 · {} → {model}（{percent:.1}%）", self.model)
                    }
                    Verdict::Consistent
                        if e.recovered
                            && e.recovered_from.map_or_else(
                                || prior.contains(&e.account_id),
                                |source| source == Verdict::Degraded,
                            ) =>
                    {
                        format!("恢复一致 · {model}（{percent:.1}%）")
                    }
                    _ => continue,
                }
            };
            needed = true;
            let line = format!("• {}：{event}\n", e.name);
            if text.chars().count() + line.chars().count() > 3700 {
                text.push_str("其余提醒请在插件巡检历史查看。\n");
                break;
            }
            text.push_str(&line);
        }
        needed.then_some(text)
    }
}

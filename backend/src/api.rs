//! 管理页面接口，账号范围由宿主事实与所选 Key 双重校验
use crate::{detector, host, inspection::Inspector, jobs::Jobs, model::ReasoningEffort, storage};
use gateway_plugin_sdk::{
    ErrorCode, PluginFault,
    call::{
        data::AccessQuery,
        host::{ModelListRequest, ModelListResult},
        management::{
            ManagementPage, ManagementRegistration, ManagementRequest, ManagementResource,
            ManagementResponse, ManagementRoute,
        },
        middleware::http::Version,
    },
    client::{HttpBody, HttpFrame, HttpRequest, TypedCall, TypedReply},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{collections::HashSet, sync::Arc};

#[derive(Serialize)]
struct SnapshotRecord<'a> {
    #[serde(flatten)]
    record: storage::Record,
    verdict: &'a str,
}

impl<'a> SnapshotRecord<'a> {
    // 账号历史按现行门槛解读原始概率，巡检轮次单独保存当时的结论。
    fn recent(mut record: storage::Record, active_status: Option<&'a str>) -> Self {
        if record.rule_version != Some(storage::RULE_VERSION) {
            record.assessment = storage::Assessment::from_record(&record);
            record.rule_version = Some(storage::RULE_VERSION);
        }
        let verdict = active_status.unwrap_or_else(|| crate::inspection::classify(&record));
        Self {
            record: record.with_reference_coverage(),
            verdict,
        }
    }
}

pub fn registration() -> ManagementRegistration {
    ManagementRegistration {
        routes: [
            ("GET", "api/snapshot"),
            ("POST", "api/manual-preferences"),
            ("POST", "api/manual-reasoning-effort"),
            ("POST", "api/models"),
            ("POST", "api/run"),
            ("POST", "api/cancel"),
            ("POST", "api/clear"),
            ("POST", "api/record"),
            ("GET", "api/inspection"),
            ("POST", "api/inspection/save"),
            ("POST", "api/inspection/action"),
            ("POST", "api/inspection/key"),
            ("POST", "api/telegram/test"),
        ]
        .into_iter()
        .map(|(method, path)| ManagementRoute {
            method: method.into(),
            path: path.into(),
            request_content_types: if method == "POST" {
                vec!["application/json".into()]
            } else {
                Vec::new()
            },
            response_content_types: vec!["application/json".into()],
        })
        .collect(),
        resources: ["web/index.html", "web/app.js", "web/app.css"]
            .into_iter()
            .map(|path| ManagementResource {
                path: path.into(),
                public: false,
            })
            .collect(),
        pages: vec![ManagementPage {
            id: "fingerprint".into(),
            title: "Codex 指纹检测".into(),
            description: Some("逐账号核对模型数字指纹与检测历史".into()),
            entry: "web/index.html".into(),
            icon: None,
        }],
        callbacks: Vec::new(),
    }
}

pub async fn handle(
    jobs: Arc<Jobs>,
    inspector: Arc<Inspector>,
    call: TypedCall<ManagementRequest>,
) -> Result<TypedReply<ManagementResponse>, PluginFault> {
    let result = route(&jobs, &inspector, &call).await;
    let (status, body) = match result {
        Ok(value) => (200, value),
        Err(e) => {
            let status = match e.code {
                ErrorCode::InvalidInput => 400,
                ErrorCode::PermissionDenied | ErrorCode::Rejected => 403,
                ErrorCode::Conflict => 409,
                _ => 502,
            };
            let message = if matches!(e.code, ErrorCode::InvalidInput | ErrorCode::Conflict) {
                e.message
            } else {
                "宿主操作未完成，请检查所选 Key、账号范围及运行状态".into()
            };
            (status, json!({"error":{"message":message,"code":e.code}}))
        }
    };
    Ok(TypedReply::new(ManagementResponse {
        status,
        headers: Vec::new(),
        content_type: "application/json".into(),
    })
    .with_payload(serde_json::to_vec(&body).map_err(|_| host::invalid())?))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Run {
    account_ids: Vec<String>,
    group_id: Option<String>,
    client_key_id: String,
    model: String,
    reasoning_effort: Option<ReasoningEffort>,
    #[serde(default = "default_concurrency")]
    concurrency: usize,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Selection {
    account_ids: Vec<String>,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Key {
    client_key_id: String,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Detail {
    account_id: String,
    id: String,
}

// 手动选择单独占用一个已声明的对象记录，旧版本只读取同命名空间的 catalog。
const MANUAL_PREFERENCES: &str = "manual-preferences";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ManualPreferences {
    group_id: String,
    client_key_id: String,
    model: String,
    concurrency: u8,
}

impl Default for ManualPreferences {
    fn default() -> Self {
        Self {
            group_id: String::new(),
            client_key_id: String::new(),
            model: String::new(),
            concurrency: 1,
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct SavePreferences {
    expected_version: Option<u64>,
    choices: ManualPreferences,
}

async fn save_preferences(call: &TypedCall<ManagementRequest>) -> Result<Value, PluginFault> {
    let SavePreferences {
        expected_version,
        choices,
    } = decode(call)?;
    let (current, version): (ManualPreferences, _) =
        storage::json_load(&call.host, "inspections", MANUAL_PREFERENCES).await?;
    if current == choices {
        return Ok(json!({ "version": version }));
    }
    if version != expected_version {
        return Err(PluginFault::new(
            ErrorCode::Conflict,
            "其他页面已更新手动选择，请刷新后重选",
        ));
    }
    if !(1..=3).contains(&choices.concurrency)
        || [&choices.group_id, &choices.client_key_id, &choices.model]
            .iter()
            .any(|v| v.len() > 200 || v.trim() != v.as_str() || v.chars().any(char::is_control))
        || (!choices.model.is_empty() && choices.client_key_id.is_empty())
    {
        return Err(invalid("手动选择格式无效"));
    }
    if choices.group_id != current.group_id
        && !choices.group_id.is_empty()
        && !groups(call).await?.iter().any(|g| {
            g["id"].as_str() == Some(choices.group_id.as_str())
                && g["enabled"].as_bool() != Some(false)
        })
    {
        return Err(invalid("分组已不可用，请重新选择"));
    }
    if choices.client_key_id != current.client_key_id
        && !choices.client_key_id.is_empty()
        && !host::keys(&call.host)
            .await?
            .iter()
            .any(|k| k.enabled && k.id == choices.client_key_id)
    {
        return Err(invalid("执行 Key 已不可用，请重新选择"));
    }
    let next = storage::json_put(
        &call.host,
        "inspections",
        MANUAL_PREFERENCES,
        &choices,
        version,
    )
    .await?;
    Ok(json!({ "version": next }))
}

const MANUAL_EFFORT: &str = "manual-reasoning-effort";

#[derive(Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct EffortPreference {
    reasoning_effort: Option<ReasoningEffort>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct SaveEffort {
    choice: EffortPreference,
    expected_version: Option<u64>,
}

async fn save_effort(call: &TypedCall<ManagementRequest>) -> Result<Value, PluginFault> {
    let req: SaveEffort = decode(call)?;
    let (current, version): (EffortPreference, _) =
        storage::json_load(&call.host, "inspections", MANUAL_EFFORT).await?;
    if current == req.choice {
        return Ok(json!({"version": version}));
    }
    if version != req.expected_version {
        return Err(PluginFault::new(
            ErrorCode::Conflict,
            "其他页面已更新思考强度，请刷新后重选",
        ));
    }
    let next = storage::json_put(
        &call.host,
        "inspections",
        MANUAL_EFFORT,
        &req.choice,
        version,
    )
    .await?;
    Ok(json!({"version": next}))
}

fn default_concurrency() -> usize {
    1
}

fn decode<T: serde::de::DeserializeOwned>(
    call: &TypedCall<ManagementRequest>,
) -> Result<T, PluginFault> {
    if call.payload.len() > 65536 {
        return Err(invalid("请求过大"));
    }
    serde_json::from_slice(&call.payload).map_err(|_| invalid("请求格式错误"))
}
fn invalid(message: &str) -> PluginFault {
    PluginFault::new(ErrorCode::InvalidInput, message)
}

pub fn valid_run(model: &str, concurrency: usize, ids: &[String]) -> bool {
    !model.trim().is_empty()
        && model.len() <= 200
        && !model.chars().any(char::is_control)
        && !model.contains(['(', ')'])
        && (1..=3).contains(&concurrency)
        && !ids.is_empty()
        && ids.len() <= 200
        && ids.iter().collect::<HashSet<_>>().len() == ids.len()
}

async fn route(
    jobs: &Jobs,
    inspector: &Inspector,
    call: &TypedCall<ManagementRequest>,
) -> Result<Value, PluginFault> {
    match (call.request.method.as_str(), call.request.path.as_str()) {
        ("POST", "api/manual-preferences") => save_preferences(call).await,
        ("POST", "api/manual-reasoning-effort") => save_effort(call).await,
        ("GET", "api/inspection") => inspector.snapshot(&call.host).await,
        ("POST", "api/inspection/save") => inspector.save(&call.host, decode(call)?).await,
        ("POST", "api/inspection/action") => {
            inspector.action(&call.host, jobs, decode(call)?).await
        }
        ("POST", "api/inspection/key") => {
            let req: Key = decode(call)?;
            let ids = crate::inspection::check_scope(&call.host, &req.client_key_id, None).await?;
            Ok(json!({"groupIds":ids}))
        }
        ("POST", "api/telegram/test") => {
            tokio::select! {
                _ = call.cancellation.cancelled() => Err(PluginFault::new(ErrorCode::Cancelled, "连接检查已取消")),
                result = inspector.telegram.check_connection() => result
                    .map(|()| json!({"checked":true}))
                    .map_err(|error| invalid(&error)),
            }
        }
        ("GET", "api/snapshot") => {
            let accounts = accounts(call).await?;
            let keys = host::keys(&call.host).await?;
            let groups = groups(call).await?;
            let (choices, version): (ManualPreferences, _) =
                storage::json_load(&call.host, "inspections", MANUAL_PREFERENCES).await?;
            let (effort, effort_version): (EffortPreference, _) =
                storage::json_load(&call.host, "inspections", MANUAL_EFFORT).await?;
            let mut rows = Vec::new();
            for account in accounts {
                let history = jobs.history(&call.host, &account.account_id).await?;
                let active = jobs
                    .active
                    .lock()
                    .await
                    .get(&account.account_id)
                    .map(|a| (a.record_id.clone(), a.progress.clone()));
                let records: Vec<_> = history
                    .records
                    .iter()
                    .map(|record| {
                        let status = active
                            .as_ref()
                            .filter(|(id, _)| id == &record.id)
                            .map(|(_, progress)| progress.status.as_str());
                        SnapshotRecord::recent(record.summary(), status)
                    })
                    .collect();
                rows.push(json!({
                    "id": account.account_id, "name": account.name, "email": account.email,
                    "groupIds": account.group_ids, "enabled": account.enabled,
                    "running": active.as_ref().map(|(_, progress)| progress), "records": records
                }));
            }
            Ok(
                json!({"manualPreferences":{"choices":choices,"version":version},"manualReasoningEffort":{"choice":effort,"version":effort_version},"accounts":rows,"keys":keys,"groups":groups,"storageError":*jobs.storage_error.lock().await,"detectorRevision":detector::revision(),"aliases":{"gpt-6.1-sol":"gpt-6-astra","deepseek-flash":"deepseek-v4.1-flash-1017"}}),
            )
        }
        ("POST", "api/models") => {
            let req: Key = decode(call)?;
            let (result, _): (ModelListResult, _) = host::metadata(
                &call.host,
                "host.models.list",
                &ModelListRequest {
                    client_key_id: req.client_key_id,
                    protocol: "openai".into(),
                    client_version: concat!(
                        "cprs-plugin-codex-fingerprint/",
                        env!("CARGO_PKG_VERSION")
                    )
                    .into(),
                },
                Vec::new(),
            )
            .await?;
            Ok(json!(result))
        }
        ("POST", "api/run") => {
            let req: Run = decode(call)?;
            if !valid_run(&req.model, req.concurrency, &req.account_ids) {
                return Err(invalid("请选择模型、1–3 并发及最多 200 个不同账号"));
            }
            let accounts = accounts(call).await?;
            for id in &req.account_ids {
                let Some(a) = accounts.iter().find(|a| &a.account_id == id) else {
                    return Err(invalid("所选账号已不存在"));
                };
                if !a.enabled
                    || req
                        .group_id
                        .as_ref()
                        .is_some_and(|g| !a.group_ids.contains(g))
                {
                    return Err(invalid("所选账号已停用或不属于当前分组"));
                }
            }
            // 账号权限先检查；模型资格交给实际执行，避免把公开模型别名当成上游名
            let access = call
                .host
                .check_access(AccessQuery {
                    client_key_id: req.client_key_id.clone(),
                    account_ids: req.account_ids.clone(),
                    upstream_model: None,
                })
                .await?;
            if access.accounts.len() != req.account_ids.len()
                || access.accounts.iter().any(|a| !a.allowed)
            {
                return Err(invalid("所选 Key 无权访问部分账号，请选择覆盖该分组的 Key"));
            }
            let mut started = 0;
            let mut busy = 0;
            for id in req.account_ids {
                if jobs
                    .submit(
                        &call.host,
                        id,
                        req.client_key_id.clone(),
                        req.model.trim().into(),
                        req.reasoning_effort,
                        req.concurrency,
                    )
                    .await?
                {
                    started += 1;
                } else {
                    busy += 1;
                }
            }
            Ok(json!({"started":started,"busy":busy}))
        }
        ("POST", "api/cancel") => {
            let req: Selection = decode(call)?;
            Ok(json!({"cancelled":jobs.cancel(&req.account_ids).await}))
        }
        ("POST", "api/clear") => {
            let req: Selection = decode(call)?;
            if req.account_ids.is_empty() || req.account_ids.len() > 10000 {
                return Err(invalid("请选择要清空记录的账号"));
            }
            let accounts = accounts(call).await?;
            if req
                .account_ids
                .iter()
                .any(|id| !accounts.iter().any(|a| &a.account_id == id))
            {
                return Err(invalid("所选账号不存在"));
            }
            Ok(json!({"cleared":jobs.clear(&call.host,&req.account_ids).await?}))
        }
        ("POST", "api/record") => {
            let req: Detail = decode(call)?;
            let history = jobs.history(&call.host, &req.account_id).await?;
            let summary = history
                .records
                .into_iter()
                .find(|r| r.id == req.id)
                .ok_or_else(|| invalid("记录不存在或已被清空"))?;
            let mut record = crate::storage::detail(&call.host, &req.account_id, &req.id).await?;
            record.status = summary.status;
            record.error = summary.error;
            let active = jobs.active.lock().await;
            let status = active
                .get(&req.account_id)
                .filter(|task| task.record_id == record.id)
                .map(|task| task.progress.status.as_str());
            Ok(json!(SnapshotRecord::recent(record, status)))
        }
        _ => Err(invalid("管理接口不存在")),
    }
}

async fn groups(call: &TypedCall<ManagementRequest>) -> Result<Vec<Value>, PluginFault> {
    admin_items(call, "/api/admin/account-groups/options").await
}

struct DirectoryAccount {
    account_id: String,
    name: String,
    email: Option<String>,
    group_ids: Vec<String>,
    enabled: bool,
}

async fn accounts(
    call: &TypedCall<ManagementRequest>,
) -> Result<Vec<DirectoryAccount>, PluginFault> {
    let items = admin_items(call, "/api/admin/accounts?provider=openai").await?;
    items
        .into_iter()
        .map(|a| {
            let text = |key: &str| a[key].as_str().map(str::to_owned).ok_or_else(host::invalid);
            let group_ids = a["groups"]
                .as_array()
                .ok_or_else(host::invalid)?
                .iter()
                .map(|g| {
                    g["id"]
                        .as_str()
                        .map(str::to_owned)
                        .ok_or_else(host::invalid)
                })
                .collect::<Result<Vec<_>, _>>()?;
            Ok(DirectoryAccount {
                account_id: text("id")?,
                name: text("name")?,
                email: a["email"].as_str().map(str::to_owned),
                group_ids,
                enabled: a["enabled"].as_bool().ok_or_else(host::invalid)?,
            })
        })
        .collect()
}

async fn admin_items(
    call: &TypedCall<ManagementRequest>,
    base: &str,
) -> Result<Vec<Value>, PluginFault> {
    let mut groups = Vec::new();
    let mut page = 1;
    loop {
        // 复用当前管理员请求身份，只读既有分组接口，不保留 Cookie 或管理凭据
        let headers = call
            .request
            .headers
            .iter()
            .filter(|h| {
                h.name.eq_ignore_ascii_case("cookie")
                    || h.name.eq_ignore_ascii_case("x-api-key")
                    || h.name.eq_ignore_ascii_case("authorization")
            })
            .cloned()
            .collect();
        let mut response = call
            .host
            .dispatch_http(HttpRequest {
                settings: Value::Null,
                method: "GET".into(),
                uri: format!(
                    "{base}{}page={page}&pageSize=200",
                    if base.contains('?') { '&' } else { '?' }
                ),
                version: Version::Http11,
                headers,
                timeout_ms: Some(15000),
                body: HttpBody::empty(),
            })
            .await?;
        if response.status != 200 {
            return Err(host::invalid());
        }
        let mut bytes = Vec::new();
        while let Some(frame) = response.body.read().await? {
            if let HttpFrame::Data(data) = frame {
                if bytes.len() + data.len() > 1048576 {
                    return Err(host::invalid());
                }
                bytes.extend(data);
            }
        }
        let value: Value = serde_json::from_slice(&bytes).map_err(|_| host::invalid())?;
        let items = value["data"]["items"]
            .as_array()
            .ok_or_else(host::invalid)?;
        groups.extend(items.iter().cloned());
        if items.len() < 200 {
            return Ok(groups);
        }
        page += 1;
        if page > 50 {
            return Err(host::invalid());
        }
    }
}

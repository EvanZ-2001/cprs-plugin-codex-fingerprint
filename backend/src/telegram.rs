//! Telegram独立出站、显式代理、脱敏错误与有限重试。
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::time::Duration;

#[derive(Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Config {
    pub telegram_enabled: bool,
    pub telegram_bot_token: String,
    pub telegram_chat_id: String,
    pub telegram_thread_id: String,
    pub telegram_proxy_mode: String,
    pub telegram_proxy_url: String,
}

pub struct Telegram {
    config: Config,
    client: Option<reqwest::Client>,
    error: Option<String>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Delivery {
    Sent,
    Retry(String, u64),
    Failed(String),
    Unknown,
}

#[derive(Clone, Default, Serialize, Deserialize)]
pub struct Notification {
    pub status: String,
    pub attempts: u8,
    pub next_at: i64,
    pub error: Option<String>,
    pub text: String,
}

impl Notification {
    pub fn not_needed() -> Self {
        Self {
            status: "not_needed".into(),
            ..Self::default()
        }
    }
    pub fn pending(text: String) -> Self {
        Self {
            status: "pending".into(),
            text,
            ..Self::default()
        }
    }
    pub fn apply(&mut self, result: Delivery, now: i64) {
        self.error = None;
        match result {
            Delivery::Sent => self.status = "sent".into(),
            Delivery::Retry(error, wait) if self.attempts < 3 => {
                self.status = "pending".into();
                self.next_at = now + wait.clamp(30, 3600) as i64;
                self.error = Some(error);
            }
            Delivery::Retry(error, _) | Delivery::Failed(error) => {
                self.status = "failed".into();
                self.error = Some(error);
            }
            Delivery::Unknown => {
                self.status = "unknown".into();
                self.error =
                    Some("发送结果未知；为避免重复，不自动重发，可核对Telegram后手动重试".into());
            }
        }
    }
}

impl Telegram {
    pub fn new(value: Value) -> Self {
        let config: Config = serde_json::from_value(value).unwrap_or_default();
        let built = build_client(&config);
        match built {
            Ok(client) => Self {
                config,
                client: Some(client),
                error: None,
            },
            Err(error) => Self {
                config,
                client: None,
                error: Some(error),
            },
        }
    }
    pub fn status(&self) -> Value {
        json!({"enabled":self.config.telegram_enabled,"configured":!self.config.telegram_bot_token.is_empty() && !self.config.telegram_chat_id.is_empty(),"proxyMode":if self.config.telegram_proxy_mode.is_empty(){"direct"}else{&self.config.telegram_proxy_mode},"error":self.error})
    }
    pub fn enabled(&self) -> bool {
        self.config.telegram_enabled
    }
    fn client(&self) -> Result<&reqwest::Client, String> {
        if !self.enabled() {
            return Err("Telegram通知未启用".into());
        }
        self.client.as_ref().ok_or_else(|| {
            self.error
                .clone()
                .unwrap_or_else(|| "通知客户端不可用".into())
        })
    }

    fn url(&self, method: &str) -> String {
        format!(
            "https://api.telegram.org/bot{}/{method}",
            self.config.telegram_bot_token
        )
    }

    pub async fn check_connection(&self) -> Result<(), String> {
        let client = self.client()?;
        for (method, body) in [
            ("getMe", json!({})),
            ("getChat", json!({"chat_id":self.config.telegram_chat_id})),
        ] {
            let response = client
                .post(self.url(method))
                .json(&body)
                .send()
                .await
                .map_err(|_| "Telegram或指定代理连接失败".to_owned())?;
            let status = response.status().as_u16();
            if status != 200 {
                return Err(format!(
                    "Telegram {method} 检查失败（HTTP {status}），请检查配置"
                ));
            }
            let bytes = read_response(response)
                .await
                .ok_or("Telegram响应读取失败或过大")?;
            let result: Value =
                serde_json::from_slice(&bytes).map_err(|_| "Telegram响应格式无效".to_owned())?;
            if result["ok"] != true
                || result["result"]["id"].as_i64().is_none()
                || (method == "getMe" && result["result"]["is_bot"] != true)
            {
                return Err(format!("Telegram {method} 检查未通过"));
            }
        }
        Ok(())
    }

    pub async fn send(&self, text: &str) -> Delivery {
        let client = match self.client() {
            Ok(client) => client,
            Err(error) => return Delivery::Failed(error),
        };
        let mut body = json!({"chat_id":self.config.telegram_chat_id,"text":text.chars().take(3900).collect::<String>(),"link_preview_options":{"is_disabled":true}});
        if !self.config.telegram_thread_id.is_empty() {
            body["message_thread_id"] = json!(
                self.config
                    .telegram_thread_id
                    .parse::<i64>()
                    .unwrap_or_default()
            );
        }
        let response = match client
            .post(self.url("sendMessage"))
            .json(&body)
            .send()
            .await
        {
            Ok(r) => r,
            Err(e) if e.is_connect() => {
                return Delivery::Retry("Telegram或指定代理连接失败".into(), 30);
            }
            Err(_) => return Delivery::Unknown,
        };
        let code = response.status().as_u16();
        // 不保存原始HTTP错误、URL或Telegram描述，避免Token/代理凭据进入日志。
        let Some(bytes) = read_response(response).await else {
            return Delivery::Unknown;
        };
        let result: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
        if code == 200 && result["ok"] == true {
            return Delivery::Sent;
        }
        if code == 429 {
            return Delivery::Retry(
                "Telegram限流".into(),
                result["parameters"]["retry_after"].as_u64().unwrap_or(60),
            );
        }
        if code >= 500 {
            return Delivery::Retry(format!("Telegram暂时不可用（HTTP {code}）"), 60);
        }
        Delivery::Failed(format!(
            "Telegram发送被拒绝（HTTP {code}），请检查Bot、Chat ID及权限"
        ))
    }
}

async fn read_response(mut response: reqwest::Response) -> Option<Vec<u8>> {
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.ok()? {
        if bytes.len() + chunk.len() > 65_536 {
            return None;
        }
        bytes.extend_from_slice(&chunk);
    }
    Some(bytes)
}

pub fn build_client(c: &Config) -> Result<reqwest::Client, String> {
    // 显式使用ring，避免本机构建aws-lc时引入高于宿主glibc的C23符号。
    let _ = rustls::crypto::ring::default_provider().install_default();
    if c.telegram_enabled {
        if c.telegram_bot_token.is_empty()
            || !c
                .telegram_bot_token
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || "_:-".contains(c))
        {
            return Err("请在插件设置填写有效的Telegram Bot Token".into());
        }
        if c.telegram_chat_id.trim().is_empty() {
            return Err("请在插件设置填写Chat ID".into());
        }
        if !c.telegram_thread_id.is_empty()
            && c.telegram_thread_id
                .parse::<i64>()
                .ok()
                .is_none_or(|id| id <= 0)
        {
            return Err("话题ID必须是正整数".into());
        }
    }
    let mut builder = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .retry(reqwest::retry::never())
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(25));
    match c.telegram_proxy_mode.as_str() {
        "" | "direct" => {}
        "proxy" => {
            let url = reqwest::Url::parse(&c.telegram_proxy_url).map_err(|_| "代理URL格式无效")?;
            if !["http", "https", "socks5", "socks5h"].contains(&url.scheme())
                || url.host_str().is_none()
                || url.query().is_some()
                || url.fragment().is_some()
                || !["", "/"].contains(&url.path())
            {
                return Err("代理须为HTTP/HTTPS/SOCKS5/SOCKS5h地址，可含认证信息".into());
            }
            builder = builder.proxy(reqwest::Proxy::all(url).map_err(|_| "代理配置无效")?);
        }
        _ => return Err("请选择直连或指定代理".into()),
    }
    builder.build().map_err(|_| "通知客户端初始化失败".into())
}

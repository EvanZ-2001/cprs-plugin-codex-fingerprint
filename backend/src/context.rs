//! 参考插件的新会话完整上下文，协议发送与客户端身份由宿主持有
use crate::model::ReasoningEffort;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use uuid::Uuid;

pub fn request(
    account: &str,
    model: &str,
    effort: Option<ReasoningEffort>,
    instructions: &str,
    prompt: &str,
) -> Value {
    let context: Value =
        serde_json::from_slice(include_bytes!("../data/codex_context.json")).expect("固定上下文");
    let thread = Uuid::now_v7();
    let turn = Uuid::now_v7().to_string();
    let now = chrono::Utc::now();
    let namespace = Uuid::new_v5(&Uuid::NAMESPACE_OID, thread.to_string().as_bytes());
    let mut installation: [u8; 16] =
        Sha256::digest(format!("codex-installation:{account}").as_bytes())[..16]
            .try_into()
            .unwrap();
    installation[6] = (installation[6] & 15) | 64;
    installation[8] = (installation[8] & 63) | 128;
    let installation = Uuid::from_bytes(installation).to_string();
    let window = format!("{thread}:0");
    let tools = serde_json::to_vec(&context["tools"]).unwrap();
    let base = context["base_instructions"].as_str().unwrap();
    let message = |id: String, role: &str, parts: Vec<(String, String)>| json!({"type":"message","id":id,"role":role,"content":parts.iter().map(|(_,text)|json!({"type":"input_text","text":text})).collect::<Vec<_>>(),"internal_chat_message_metadata_passthrough":{"turn_id":turn,"create_time":now.timestamp_micros() as f64/1e6,"content_item_kinds":parts.iter().map(|(kind,_)|kind).collect::<Vec<_>>()}});
    let mut input = vec![
        json!({"type":"additional_tools","id":format!("at_{}",Uuid::new_v5(&namespace,&tools)),"role":"developer","tools":context["tools"]}),
        message(
            format!("msg_{}", Uuid::new_v5(&namespace, base.as_bytes())),
            "developer",
            vec![("model.base_instructions".into(), base.into())],
        ),
    ];
    for (i, m) in context["messages"].as_array().unwrap().iter().enumerate() {
        let mut parts = Vec::new();
        if i == 0 && !instructions.is_empty() {
            parts.push(("generic.developer_instructions".into(), instructions.into()));
        }
        parts.extend(m["content"].as_array().unwrap().iter().map(|p| {
            (
                p["kind"].as_str().unwrap().into(),
                p["text"].as_str().unwrap().into(),
            )
        }));
        input.push(message(
            format!("msg_{}", Uuid::now_v7()),
            m["role"].as_str().unwrap(),
            parts,
        ));
    }
    input.push(message(
        format!("msg_{}", Uuid::now_v7()),
        "user",
        vec![(
            "environments.environment_context".into(),
            include_str!("../data/codex_environment.txt")
                .replace("%s", &now.format("%Y-%m-%d").to_string()),
        )],
    ));
    input.push(message(
        format!("msg_{}", Uuid::now_v7()),
        "user",
        vec![("user.text".into(), prompt.into())],
    ));
    let metadata = json!({"installation_id":installation,"session_id":thread,"thread_id":thread,"agent_name":"/root","turn_id":turn,"window_id":window,"window_number":0,"context_window_id":Uuid::now_v7(),"request_kind":"turn","history_initialization":"new","root_turn_id":turn,"thread_source":"user","turn_trigger":"user","sandbox":"seccomp","sandbox_mode":"workspace-write","auto_review_enabled":true,"node_repl_auto_review_required":true,"node_repl_disabled":false,"turn_started_at_unix_ms":now.timestamp_millis(),"analytics_enabled":true,"model":model});
    let mut reasoning = json!({"context":"all_turns"});
    if let Some(effort) = effort {
        reasoning["effort"] = json!(effort);
    }
    json!({"model":model,"stream":true,"input":input,"tool_choice":"auto","parallel_tool_calls":false,"reasoning":reasoning,"store":false,"include":["reasoning.encrypted_content"],"prompt_cache_key":thread,"text":{"verbosity":"low"},"client_metadata":{"thread_id":thread,"x-codex-window-id":window,"turn_id":turn,"root_turn_id":turn,"x-codex-turn-metadata":metadata.to_string(),"x-codex-installation-id":installation,"session_id":thread}})
}

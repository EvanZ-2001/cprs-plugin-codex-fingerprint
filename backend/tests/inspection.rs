//! 调度边界、结果语义和通知状态机。
use cprs_plugin_codex_fingerprint::{
    inspection::{advance, classify},
    storage::{Assessment, GrayReason, RULE_VERSION, Record, Verdict},
    telegram::{Config, Delivery, Notification, build_client},
};
use serde_json::json;

#[test]
fn interval_skips_all_missed_slots_and_handles_clock_rollback() {
    assert_eq!(advance(100, 100, 6), 21700);
    assert_eq!(advance(100, 100 + 86400 + 60, 6), 108100);
    assert_eq!(advance(0, 123, 6), 21723);
}
#[test]
fn partial_invalid_and_legacy_records_do_not_become_mismatch() {
    let base = json!({"id":"old","model":"gpt-6.1-sol","time":"","status":"completed","error":null,"duration_ms":0,"concurrency":1,"detector_revision":"old","samples":[],"usage":{},"attribution":{"decision":"","prediction":"gpt-6-astra","prediction_name":"gpt-6-astra/6.1-sol","family_prediction_name":"GPT","probability":0.99,"used_outputs":3,"sequence":{"autocorrelation":0.0,"small_step_share":0.0,"model_like":true},"results":[],"diagnostics":[]}});
    let mut r: Record = serde_json::from_value(base).unwrap();
    assert!(r.inspection.is_none());
    assert_eq!(classify(&r), "consistent");
    r.attribution.as_mut().unwrap().prediction = "gpt-5.6-luna".into();
    assert_eq!(classify(&r), "mismatch");
    r.status = "partial".into();
    assert_eq!(classify(&r), "inconclusive");
    r.status = "completed".into();
    r.attribution.as_mut().unwrap().decision = "not_model".into();
    assert_eq!(classify(&r), "inconclusive");
    r.status = "failed".into();
    assert_eq!(classify(&r), "failed");
}
#[test]
fn calibrated_probability_applies_to_one_candidate_before_model_comparison() {
    for (request, candidate, probability, verdict) in [
        (
            "gpt-6.3-astra",
            "gpt-6.3-astra",
            0.80_f64.next_down(),
            Verdict::Gray,
        ),
        ("gpt-6.3-astra", "gpt-6.3-astra", 0.80, Verdict::Consistent),
        (
            "gpt-6.3-astra",
            "gpt-6.3-astra",
            0.80_f64.next_up(),
            Verdict::Consistent,
        ),
        (
            "gpt-6-astra",
            "openai/GPT-6.1-SOL",
            0.80,
            Verdict::Consistent,
        ),
        ("gpt-6.1-sol", "gpt-6-astra", 0.80, Verdict::Consistent),
        ("gpt-5.6-luna", "gpt-5.6-luna", 0.80, Verdict::Consistent),
        ("gpt-6-luna", "gpt-6-luna", 0.80, Verdict::Consistent),
        ("gpt-5.6-luna", "gpt-6-luna", 0.80, Verdict::Degraded),
        ("gpt-6-luna", "gpt-5.6-luna", 0.80, Verdict::Degraded),
        ("gpt-6.2-sol", "gpt-6-luna", 0.80, Verdict::Degraded),
        ("gpt-6-luna", "gpt-6.2-sol", 0.80, Verdict::Routed),
        ("outside-the-bank", "gpt-6.2-sol", 0.80, Verdict::Routed),
        ("gpt-6.2-sol", "gpt-6-luna", 0.79999, Verdict::Gray),
        ("gpt-6.3-astra", "gpt-6.2-astra", 0.79999, Verdict::Gray),
        ("gpt-6.3-astra", "gpt-6.2-astra", 0.80, Verdict::Routed),
        (
            "claude-sonnet-5",
            "claude-sonnet-5",
            0.80,
            Verdict::Consistent,
        ),
    ] {
        let result =
            Assessment::from_candidate(request, candidate, Some(probability), RULE_VERSION)
                .unwrap();
        assert_eq!(result.verdict, verdict);
        if verdict == Verdict::Gray {
            assert_eq!(result.reason, Some(GrayReason::BelowThreshold));
            assert!(result.model.is_none());
        } else {
            assert!(result.reason.is_none());
            assert!(result.model.is_some());
        }
    }
    for (version, threshold) in [(1, 0.85_f64), (2, 0.95), (3, 0.80)] {
        let verdict = |probability| {
            Assessment::from_candidate("gpt-6.2-sol", "gpt-6-luna", Some(probability), version)
                .unwrap()
                .verdict
        };
        assert_eq!(verdict(threshold.next_down()), Verdict::Gray);
        assert_eq!(verdict(threshold), Verdict::Degraded);
        assert_eq!(verdict(threshold.next_up()), Verdict::Degraded);
    }
    for unavailable in [
        None,
        Some(f64::NAN),
        Some(f64::INFINITY),
        Some(-0.1),
        Some(1.01),
    ] {
        assert!(Assessment::from_candidate("a", "b", unavailable, RULE_VERSION).is_none());
    }
}

#[test]
fn not_model_is_gray_for_one_two_or_three_valid_answers_and_never_for_cancelled_jobs() {
    let mut r: Record = serde_json::from_value(json!({
        "id":"r","model":"gpt-6-luna","rule_version":1,"time":"","status":"partial",
        "error":null,"duration_ms":0,"concurrency":1,"detector_revision":"test","samples":[],
        "usage":{},"attribution":{"decision":"not_model","prediction":"","prediction_name":"",
        "family_prediction_name":"","probability":null,"used_outputs":1,
        "sequence":{"autocorrelation":0,"small_step_share":0,"model_like":false},
        "results":[],"diagnostics":[]}
    }))
    .unwrap();
    for n in 1..=3 {
        r.attribution.as_mut().unwrap().used_outputs = n;
        r.status = if n == 3 { "completed" } else { "partial" }.into();
        r.assessment = Assessment::from_record(&r);
        assert_eq!(classify(&r), "gray");
        let a = r.assessment.as_ref().unwrap();
        assert_eq!(a.reason, Some(GrayReason::NotModel));
        assert!(a.model.is_none());
    }
    r.status = "cancelled".into();
    assert!(Assessment::from_record(&r).is_none());
    assert_eq!(classify(&r), "cancelled");
    r.status = "partial".into();
    r.attribution.as_mut().unwrap().decision = "partial".into();
    r.attribution.as_mut().unwrap().used_outputs = 2;
    r.assessment = Assessment::from_record(&r);
    assert_eq!(classify(&r), "inconclusive");
}

#[test]
fn notification_retries_are_bounded_and_uncertain_delivery_is_not_replayed() {
    let mut n = Notification::pending("summary".into());
    for attempt in 1..=3 {
        n.attempts = attempt;
        n.apply(Delivery::Retry("limited".into(), 120), 100);
    }
    assert_eq!(n.status, "failed");
    n.apply(Delivery::Unknown, 100);
    assert_eq!(n.status, "unknown");
    n.apply(Delivery::Sent, 100);
    assert_eq!(n.status, "sent");
    assert!(n.error.is_none());
}
#[test]
fn rejects_unsupported_or_malformed_proxy_without_exposing_secret() {
    for url in [
        "file:///tmp/private",
        "socks4://localhost:1234",
        "http://u:password@127.0.0.1:1234/path",
        "http://",
    ] {
        let c = Config {
            telegram_proxy_mode: "proxy".into(),
            telegram_proxy_url: url.into(),
            ..Default::default()
        };
        let error = build_client(&c).err().unwrap();
        assert!(!error.contains("password"));
    }
    for scheme in ["http", "https", "socks5", "socks5h"] {
        assert!(
            build_client(&Config {
                telegram_proxy_mode: "proxy".into(),
                telegram_proxy_url: format!("{scheme}://u:p@127.0.0.1:1080"),
                ..Default::default()
            })
            .is_ok()
        );
    }
}
#[tokio::test]
async fn http_connect_uses_configured_authenticated_proxy_and_fails_closed() {
    use tokio::{
        io::{AsyncReadExt, AsyncWriteExt},
        net::TcpListener,
    };
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let proxy = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut bytes = vec![0; 8192];
        let n = socket.read(&mut bytes).await.unwrap();
        let text = String::from_utf8_lossy(&bytes[..n]);
        assert!(text.starts_with("CONNECT example.invalid:443"));
        assert!(
            text.to_ascii_lowercase()
                .contains("proxy-authorization: basic dtpw")
        );
        socket
            .write_all(b"HTTP/1.1 502 Bad Gateway\r\nContent-Length: 0\r\n\r\n")
            .await
            .unwrap();
    });
    let c = Config {
        telegram_proxy_mode: "proxy".into(),
        telegram_proxy_url: format!("http://u:p@{address}"),
        ..Default::default()
    };
    assert!(
        build_client(&c)
            .unwrap()
            .get("https://example.invalid/")
            .send()
            .await
            .is_err()
    );
    proxy.await.unwrap();
}
#[tokio::test]
async fn socks5h_resolves_at_proxy_and_preserves_authentication() {
    use tokio::{
        io::{AsyncReadExt, AsyncWriteExt},
        net::TcpListener,
    };
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let proxy = tokio::spawn(async move {
        let (mut s, _) = listener.accept().await.unwrap();
        let mut head = [0; 2];
        s.read_exact(&mut head).await.unwrap();
        assert_eq!(head[0], 5);
        let mut methods = vec![0; head[1] as usize];
        s.read_exact(&mut methods).await.unwrap();
        assert!(methods.contains(&2));
        s.write_all(&[5, 2]).await.unwrap();
        s.read_exact(&mut head).await.unwrap();
        assert_eq!(head, [1, 1]);
        let mut user = [0; 1];
        s.read_exact(&mut user).await.unwrap();
        assert_eq!(&user, b"u");
        let mut len = [0; 1];
        s.read_exact(&mut len).await.unwrap();
        let mut password = vec![0; len[0] as usize];
        s.read_exact(&mut password).await.unwrap();
        assert_eq!(&password, b"p");
        s.write_all(&[1, 0]).await.unwrap();
        let mut request = [0; 5];
        s.read_exact(&mut request).await.unwrap();
        assert_eq!(&request[..4], &[5, 1, 0, 3]);
        let mut name = vec![0; request[4] as usize];
        s.read_exact(&mut name).await.unwrap();
        assert_eq!(&name, b"example.invalid");
        let mut port = [0; 2];
        s.read_exact(&mut port).await.unwrap();
        assert_eq!(u16::from_be_bytes(port), 443);
        s.write_all(&[5, 5, 0, 1, 0, 0, 0, 0, 0, 0]).await.unwrap();
    });
    let c = Config {
        telegram_proxy_mode: "proxy".into(),
        telegram_proxy_url: format!("socks5h://u:p@{address}"),
        ..Default::default()
    };
    assert!(
        build_client(&c)
            .unwrap()
            .get("https://example.invalid/")
            .send()
            .await
            .is_err()
    );
    proxy.await.unwrap();
}

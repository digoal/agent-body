use std::io::{Read, Write};
use std::net::TcpListener;
use std::thread;

use agent_body::audit::siem::{export_outbox_records, push_webhook, validate_webhook_url};
use agent_body::audit::{AuditEventInput, AuditLogger};
use agent_body::storage::Storage;
use serde_json::Value;
use tempfile::TempDir;

fn open_temp_storage() -> (TempDir, Storage) {
    let dir = TempDir::new().expect("create temp dir");
    let db_path = dir.path().join("body.db");
    let storage = Storage::open(&db_path).expect("open sqlite storage");
    (dir, storage)
}

fn seed_audit(storage: &Storage, action: &str, outcome: &str, trace_id: &str) -> String {
    let rec = AuditLogger::record(
        storage,
        AuditEventInput::in_agent("cli", "security", action)
            .with_session("session-siem-test")
            .with_trace(trace_id)
            .with_target("secret", "cfg/app.toml")
            .with_outcome(outcome),
    )
    .expect("record audit event")
    .expect("audit event should not be folded");
    rec.event_id
}

#[test]
fn siem_export_jsonl_and_limit() {
    let (_dir, storage) = open_temp_storage();
    let id1 = seed_audit(&storage, "siem_export_ok", "success", "trace-siem-1");
    let id2 = seed_audit(&storage, "siem_export_blocked", "blocked", "trace-siem-2");

    let all_jsonl = export_outbox_records(storage.provider().as_ref(), "jsonl", 0)
        .expect("export all jsonl");
    let lines: Vec<&str> = all_jsonl.lines().filter(|l| !l.trim().is_empty()).collect();
    assert_eq!(lines.len(), 2, "expected 2 JSONL lines, got: {all_jsonl}");

    let mut seen_ids = Vec::new();
    for line in lines {
        let val: Value = serde_json::from_str(line).expect("valid json line");
        let eid = val["audit_record"]["event_id"]
            .as_str()
            .expect("audit_record.event_id");
        seen_ids.push(eid.to_string());
    }
    assert!(seen_ids.contains(&id1));
    assert!(seen_ids.contains(&id2));

    let limited = export_outbox_records(storage.provider().as_ref(), "jsonl", 1)
        .expect("export limited jsonl");
    assert_eq!(limited.lines().count(), 1);
}

#[test]
fn siem_export_otlp_json_structure() {
    let (_dir, storage) = open_temp_storage();
    let eid = seed_audit(&storage, "policy_deny", "blocked", "trace-otlp-99");

    let raw = export_outbox_records(storage.provider().as_ref(), "otlp-json", 0)
        .expect("export otlp-json");
    let doc: Value = serde_json::from_str(&raw).expect("valid otlp json");

    let resource_logs = doc["resourceLogs"].as_array().expect("resourceLogs array");
    assert_eq!(resource_logs.len(), 1);
    let svc_attr = &resource_logs[0]["resource"]["attributes"][0];
    assert_eq!(svc_attr["key"], "service.name");
    assert_eq!(svc_attr["value"]["stringValue"], "agent-body");

    let scope_logs = resource_logs[0]["scopeLogs"]
        .as_array()
        .expect("scopeLogs array");
    assert_eq!(scope_logs[0]["scope"]["name"], "agent-body.audit.siem");

    let log_records = scope_logs[0]["logRecords"]
        .as_array()
        .expect("logRecords array");
    assert_eq!(log_records.len(), 1);
    let rec = &log_records[0];
    assert_eq!(rec["traceId"], "trace-otlp-99");
    assert_eq!(rec["severityText"], "ERROR");
    let body_str = rec["body"]["stringValue"].as_str().expect("body stringValue");
    let body_val: Value = serde_json::from_str(body_str).expect("embedded payload json");
    assert_eq!(body_val["audit_record"]["event_id"], eid);

    assert!(export_outbox_records(storage.provider().as_ref(), "xml", 0).is_err());
}

#[test]
fn siem_webhook_delivers_http_post_and_handles_non_2xx() {
    let (_dir, storage) = open_temp_storage();
    let _eid = seed_audit(&storage, "webhook_test", "success", "trace-wh-1");
    let body = export_outbox_records(storage.provider().as_ref(), "otlp-json", 0)
        .expect("export otlp-json");

    let listener = TcpListener::bind("127.0.0.1:0").expect("bind mock server");
    let addr = listener.local_addr().expect("local addr");
    let server = thread::spawn(move || {
        let (mut stream, _) = listener.accept().expect("accept conn");
        let mut buf = Vec::new();
        let mut tmp = [0u8; 4096];
        loop {
            let n = stream.read(&mut tmp).expect("read request");
            if n == 0 {
                break;
            }
            buf.extend_from_slice(&tmp[..n]);
            let s = String::from_utf8_lossy(&buf);
            if let Some(hdr_end) = s.find("\r\n\r\n") {
                let headers = &s[..hdr_end];
                let content_len = headers
                    .lines()
                    .find_map(|line| {
                        let lower = line.to_ascii_lowercase();
                        lower
                            .strip_prefix("content-length:")
                            .and_then(|v| v.trim().parse::<usize>().ok())
                    })
                    .unwrap_or(0);
                if buf.len() >= hdr_end + 4 + content_len {
                    break;
                }
            }
        }
        let req_str = String::from_utf8(buf).expect("utf8 request");
        let resp = "HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok";
        stream.write_all(resp.as_bytes()).expect("write response");
        stream.flush().expect("flush response");
        req_str
    });

    let url = format!("http://{}/v1/logs", addr);
    let status = push_webhook(&url, "application/json", &body, 5).expect("push webhook ok");
    assert_eq!(status, 200);

    let captured = server.join().expect("join server");
    let captured_lower = captured.to_ascii_lowercase();
    assert!(captured.starts_with("POST /v1/logs HTTP/1.1"));
    assert!(captured_lower.contains("content-type: application/json"));
    assert!(captured.ends_with(&body));

    // Non-2xx server should return Err
    let err_listener = TcpListener::bind("127.0.0.1:0").expect("bind err server");
    let err_addr = err_listener.local_addr().expect("err local addr");
    let err_server = thread::spawn(move || {
        let (mut stream, _) = err_listener.accept().expect("accept err conn");
        let mut tmp = [0u8; 2048];
        let _ = stream.read(&mut tmp);
        let resp = "HTTP/1.1 500 Internal Server Error\r\nContent-Length: 4\r\nConnection: close\r\n\r\nboom";
        stream.write_all(resp.as_bytes()).expect("write err resp");
        stream.flush().expect("flush err resp");
    });
    let err_url = format!("http://{}/v1/logs", err_addr);
    assert!(push_webhook(&err_url, "application/json", "{}", 5).is_err());
    err_server.join().expect("join err server");
}

#[test]
fn siem_webhook_rejects_malformed_and_crlf_urls() {
    let bad_urls = [
        "",
        "ftp://siem.example.com/logs",
        "http://",
        "http:///only-path",
        "http://siem.local:0/logs",
        "http://siem.local:notaport/logs",
        "http://siem.local/logs\r\nX-Injected: 1",
        "http://siem.local\n/logs",
        "http://[::1/logs",
    ];
    for url in bad_urls {
        assert!(
            validate_webhook_url(url).is_err(),
            "expected invalid URL to be rejected: {url:?}"
        );
    }
    assert!(validate_webhook_url("http://127.0.0.1:4318/v1/logs").is_ok());
    assert!(validate_webhook_url("https://siem.example.com/ingest?token=ok").is_ok());
    assert!(validate_webhook_url("http://[::1]:4318/v1/logs").is_ok());
    assert!(push_webhook("http://127.0.0.1:4318/v1/logs", "application/json\r\nX-Bad: 1", "{}", 1).is_err());
}

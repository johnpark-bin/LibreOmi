//! MCP 서버를 실제 소켓으로 띄우고 프로토콜을 직접 말해 본다. 계약은 docs/specs/mcp.md에 있다.

use std::{
    collections::HashMap,
    io::{ErrorKind, Read, Write},
    net::{SocketAddr, TcpStream},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use serde_json::{Value, json};
use weft_core::{
    mcp::{Mcp, McpError},
    model::{Conversation, Segment},
    platform::{PlatformResult, SecretStore},
    store::Store,
};

const MODERN: &str = "2026-07-28";
const SECRET_WORDS: &str = "아무에게도 말하지 않은 전사";

#[derive(Default)]
struct Secrets(Mutex<HashMap<String, String>>);

impl SecretStore for Secrets {
    fn get(&self, key: &str) -> PlatformResult<Option<String>> {
        Ok(self.0.lock().unwrap().get(key).cloned())
    }
    fn set(&self, key: &str, value: &str) -> PlatformResult<()> {
        let mut map = self.0.lock().unwrap();
        if value.is_empty() {
            map.remove(key);
        } else {
            map.insert(key.into(), value.into());
        }
        Ok(())
    }
}

struct Server {
    mcp: Mcp,
    secrets: Arc<Secrets>,
    address: SocketAddr,
    token: String,
    _dir: tempfile::TempDir,
}

fn server() -> Server {
    let dir = tempfile::tempdir().unwrap();
    let database = dir.path().join("weft.db");
    Store::open(&database)
        .unwrap()
        .save_conversation(&Conversation {
            id: "c1".into(),
            created_at: 1_700_000_000_000,
            title: "점심".into(),
            summary: "국수".into(),
            segments: vec![Segment {
                text: SECRET_WORDS.into(),
                speaker_id: 0,
                start: 0.0,
                end: 1.0,
                is_user: false,
                start_at: None,
                end_at: None,
                raw_text: None,
                user_edited: false,
            }],
            source: None,
            stt_backend: None,
            llm_backend: None,
            topics: vec![],
            fragment: false,
            speaker_names: Default::default(),
        })
        .unwrap();
    let secrets = Arc::new(Secrets::default());
    let mcp = Mcp::new(database, secrets.clone());
    let token = mcp.issue_token().unwrap();
    let address = mcp.start("127.0.0.1:0".parse().unwrap()).unwrap();
    Server {
        mcp,
        secrets,
        address,
        token,
        _dir: dir,
    }
}

impl Server {
    fn head(&self, headers: &[(&str, &str)]) -> String {
        let mut head = format!("POST /mcp HTTP/1.1\r\nHost: {}\r\n", self.address);
        for (name, value) in headers {
            head += &format!("{name}: {value}\r\n");
        }
        head
    }

    /// 상태, 헤더, 본문.
    fn raw(&self, request: &[u8]) -> (u16, String, Value) {
        let mut stream = TcpStream::connect(self.address).unwrap();
        stream.write_all(request).unwrap();
        read(&mut stream)
    }

    fn post(&self, headers: &[(&str, &str)], body: &str) -> (u16, String, Value) {
        let bearer = format!("Bearer {}", self.token);
        let head = self.head(&[
            ("Authorization", &bearer),
            ("Content-Type", "application/json"),
            ("Accept", "application/json, text/event-stream"),
            ("Content-Length", &body.len().to_string()),
        ]);
        let extra: String = headers
            .iter()
            .map(|(n, v)| format!("{n}: {v}\r\n"))
            .collect();
        self.raw(format!("{head}{extra}\r\n{body}").as_bytes())
    }

    fn modern(&self, method: &str, mut params: Value) -> (u16, String, Value) {
        params["_meta"] = json!({
            "io.modelcontextprotocol/protocolVersion": MODERN,
            "io.modelcontextprotocol/clientCapabilities": {},
        });
        let body = json!({ "jsonrpc": "2.0", "id": 7, "method": method, "params": params });
        let mut headers = vec![("MCP-Protocol-Version", MODERN), ("Mcp-Method", method)];
        if let Some(name) = params["name"].as_str() {
            headers.push(("Mcp-Name", name));
        }
        self.post(&headers, &body.to_string())
    }

    fn legacy(&self, method: &str, params: Value) -> (u16, String, Value) {
        let body = json!({ "jsonrpc": "2.0", "id": "x", "method": method, "params": params });
        self.post(&[("MCP-Protocol-Version", "2025-06-18")], &body.to_string())
    }
}

fn read(stream: &mut TcpStream) -> (u16, String, Value) {
    let mut text = String::new();
    stream.read_to_string(&mut text).unwrap();
    let (head, body) = text.split_once("\r\n\r\n").expect("an HTTP response");
    let status = head.split(' ').nth(1).unwrap().parse().unwrap();
    let body = serde_json::from_str(body).unwrap_or(Value::Null);
    (status, head.to_ascii_lowercase(), body)
}

#[test]
fn a_current_client_discovers_lists_and_calls() {
    let s = server();
    let (status, head, body) = s.modern("server/discover", json!({}));
    assert_eq!((status, &body["id"]), (200, &json!(7)));
    assert!(head.contains("content-type: application/json"), "{head}");
    assert_eq!(body["result"]["supportedVersions"][0], MODERN);
    assert_eq!(body["result"]["resultType"], "complete");
    assert!(body["result"]["ttlMs"].is_u64());

    let (_, _, body) = s.modern("tools/list", json!({}));
    assert_eq!(body["result"]["tools"].as_array().unwrap().len(), 8);
    assert_eq!(body["result"]["cacheScope"], "public");

    let call = json!({ "name": "get_transcript", "arguments": { "id": "c1" } });
    let (status, _, body) = s.modern("tools/call", call);
    assert_eq!((status, &body["result"]["isError"]), (200, &json!(false)));
    let text = body["result"]["content"][0]["text"].as_str().unwrap();
    assert!(text.contains(SECRET_WORDS), "{text}");

    let (status, _, body) = s.modern("tools/call", json!({ "name": "nope" }));
    assert_eq!((status, &body["error"]["code"]), (200, &json!(-32602)));
    for method in [
        "resources/list",
        "subscriptions/listen",
        "ping",
        "initialize",
    ] {
        let (status, _, body) = s.modern(method, json!({}));
        assert_eq!((status, &body["error"]["code"]), (404, &json!(-32601)));
    }
}

#[test]
fn an_earlier_client_opens_with_a_handshake() {
    let s = server();
    let open = |version: &str| {
        let params = json!({ "protocolVersion": version, "capabilities": {} });
        let body = json!({ "jsonrpc": "2.0", "id": 0, "method": "initialize", "params": params });
        s.post(&[], &body.to_string())
    };
    let (status, head, body) = open("2025-06-18");
    assert_eq!(status, 200);
    assert_eq!(body["result"]["protocolVersion"], "2025-06-18");
    assert_eq!(body["result"]["serverInfo"]["name"], "Weft");
    // 세션이 없으므로 세션 ID도 주지 않는다.
    assert!(!head.contains("session"), "{head}");
    let (_, _, body) = open("2024-11-05");
    assert_eq!(body["result"]["protocolVersion"], "2025-11-25");

    let ready = r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#;
    let (status, _, body) = s.post(&[("MCP-Protocol-Version", "2025-06-18")], ready);
    assert_eq!((status, body), (202, Value::Null));
    assert_eq!(s.legacy("ping", json!({})).2["result"], json!({}));
    let (_, _, body) = s.legacy("tools/list", json!({}));
    assert_eq!(body["result"]["tools"].as_array().unwrap().len(), 8);
    assert!(body["result"].get("resultType").is_none());
    let call = json!({ "name": "list_conversations", "arguments": {} });
    let (_, _, body) = s.legacy("tools/call", call);
    assert_eq!(
        (&body["id"], &body["result"]["isError"]),
        (&json!("x"), &json!(false))
    );
    let (status, _, body) = s.legacy("prompts/list", json!({}));
    assert_eq!((status, &body["error"]["code"]), (200, &json!(-32601)));
}

#[test]
fn malformed_messages_and_mismatched_headers_are_refused() {
    let s = server();
    let meta = |version: &str| {
        json!({ "_meta": {
            "io.modelcontextprotocol/protocolVersion": version,
            "io.modelcontextprotocol/clientCapabilities": {},
        } })
    };
    let list = |params: Value| {
        json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list", "params": params }).to_string()
    };
    let current = ("MCP-Protocol-Version", MODERN);
    let method = ("Mcp-Method", "tools/list");
    let deep = "[".repeat(10_000);
    for (headers, body, code) in [
        (vec![], "{", -32700),
        (vec![], deep.as_str(), -32700),
        (vec![], "[]", -32600),
        (vec![], r#"{"id":1,"result":{}}"#, -32600),
        (vec![], r#"{"id":null,"method":"tools/list"}"#, -32600),
        (vec![], &list(json!({})), -32020),
        (vec![current, method], &list(json!({})), -32602),
        (vec![current], &list(meta(MODERN)), -32020),
        (vec![method], &list(meta(MODERN)), -32020),
        (
            vec![current, ("Mcp-Method", "tools/call")],
            &list(meta(MODERN)),
            -32020,
        ),
        (
            vec![("MCP-Protocol-Version", "1900-01-01"), method],
            &list(meta("1900-01-01")),
            -32022,
        ),
        (
            vec![("MCP-Protocol-Version", "2025-03-26")],
            &list(json!({})),
            -32022,
        ),
    ] {
        let (status, _, reply) = s.post(&headers, body);
        assert_eq!(
            (status, &reply["error"]["code"]),
            (400, &json!(code)),
            "{reply}"
        );
        if code == -32022 {
            assert_eq!(reply["error"]["data"]["supported"][0], MODERN);
        }
    }
}

#[test]
fn requests_without_the_token_are_refused() {
    let s = server();
    let good = format!("Bearer {}", s.token);
    let attempt = |headers: &[(&str, &str)]| s.raw(format!("{}\r\n", s.head(headers)).as_bytes());
    // 토큰은 맞고 그다음 검사에서 걸린다.
    assert_eq!(attempt(&[("Authorization", &good)]).0, 415);
    for value in [
        "",
        "Bearer",
        "Bearer ",
        "Bearer wrong",
        &good[..good.len() - 1],
        &s.token,
    ] {
        let (status, head, _) = attempt(&[("Authorization", value)]);
        assert_eq!(status, 401, "{value}");
        assert!(head.contains("www-authenticate: bearer"), "{head}");
    }
    assert_eq!(attempt(&[]).0, 401);
    // 저장된 해시는 토큰이 아니다.
    let stored = s.secrets.0.lock().unwrap().values().next().unwrap().clone();
    assert_ne!(stored, s.token);
    assert_eq!(
        attempt(&[("Authorization", &format!("Bearer {stored}"))]).0,
        401
    );

    // 새로 만들면 앞의 것은 쓸 수 없고, 폐기하면 새것도 쓸 수 없다.
    let next = format!("Bearer {}", s.mcp.issue_token().unwrap());
    assert_eq!(attempt(&[("Authorization", &good)]).0, 401);
    assert_eq!(attempt(&[("Authorization", &next)]).0, 415);
    s.mcp.revoke_token().unwrap();
    assert!(!s.mcp.status().unwrap().has_token);
    assert_eq!(attempt(&[("Authorization", &next)]).0, 401);
    assert_eq!(attempt(&[("Authorization", "Bearer ")]).0, 401);
}

#[test]
fn a_token_revoked_before_the_body_arrives_is_refused() {
    let s = server();
    let params = json!({ "name": "get_transcript", "arguments": { "id": "c1" } });
    let body = json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": params });
    let body = body.to_string();
    let head = s.head(&[
        ("Authorization", &format!("Bearer {}", s.token)),
        ("Content-Type", "application/json"),
        ("MCP-Protocol-Version", "2025-06-18"),
        ("Content-Length", &body.len().to_string()),
    ]);
    let mut stream = TcpStream::connect(s.address).unwrap();
    stream.write_all(format!("{head}\r\n").as_bytes()).unwrap();
    std::thread::sleep(Duration::from_millis(300));
    s.mcp.revoke_token().unwrap();
    stream.write_all(body.as_bytes()).unwrap();
    let (status, _, body) = read(&mut stream);
    assert_eq!((status, body), (401, Value::Null));
}

#[test]
fn the_http_boundary_refuses_what_it_does_not_serve() {
    let s = server();
    let bearer = format!("Bearer {}", s.token);
    let auth = ("Authorization", bearer.as_str());
    let json = ("Content-Type", "application/json");
    let with = |headers: &[(&str, &str)]| s.raw(format!("{}\r\n", s.head(headers)).as_bytes()).0;
    assert_eq!(with(&[auth, json]), 411);
    assert_eq!(with(&[auth, json, ("Transfer-Encoding", "chunked")]), 411);
    assert_eq!(with(&[auth, json, ("Content-Length", "+1")]), 400);
    assert_eq!(
        with(&[auth, json, ("Content-Length", "2"), ("Content-Length", "3")]),
        400
    );
    assert_eq!(with(&[auth, json, ("Content-Length", "65537")]), 413);
    assert_eq!(
        with(&[auth, json, ("Content-Length", &"9".repeat(40))]),
        413
    );
    assert_eq!(with(&[auth, ("Origin", "http://127.0.0.1")]), 403);
    assert_eq!(with(&[auth, ("X-Long", &"a".repeat(20_000))]), 431);
    let many: Vec<_> = (0..70).map(|_| ("X-Many", "1")).collect();
    assert_eq!(with(&many), 431);
    // 다 보낸 큰 본문에도 답이 도착한다.
    assert_eq!(s.post(&[], &" ".repeat(300_000)).0, 413);

    let request = |line: &str, host: &str| {
        s.raw(
            format!("{line} HTTP/1.1\r\nHost: {host}\r\nAuthorization: {bearer}\r\n\r\n")
                .as_bytes(),
        )
    };
    let ours = s.address.to_string();
    let (status, head, _) = request("GET /mcp", &ours);
    assert_eq!(status, 405);
    assert!(head.contains("allow: post"), "{head}");
    assert_eq!(request("DELETE /mcp", &ours).0, 405);
    assert_eq!(
        request("GET /.well-known/oauth-protected-resource", &ours).0,
        404
    );
    assert_eq!(request("POST /mcp", "evil.example").0, 403);
    assert_eq!(s.raw(b"\x16\x03\x01\x02\x00\x01\r\n\r\n").0, 400);
}

#[test]
fn slow_clients_are_cut_off_and_do_not_block_others() {
    let s = server();
    let mut slow = TcpStream::connect(s.address).unwrap();
    slow.write_all(b"POST /mcp HTTP/1.1\r\n").unwrap();
    assert_eq!(s.modern("server/discover", json!({})).0, 200);
    // 조금씩 계속 보내도 시한은 늘어나지 않는다.
    let mut trickle = slow.try_clone().unwrap();
    let sender = std::thread::spawn(move || {
        while trickle.write_all(b"X-A: 1\r\n").is_ok() {
            std::thread::sleep(Duration::from_millis(500));
        }
    });
    let at = Instant::now();
    assert_eq!(read(&mut slow).0, 408);
    assert!(at.elapsed() < Duration::from_secs(15));
    drop(slow);
    sender.join().unwrap();
}

#[test]
fn too_many_connections_from_one_peer_are_dropped_until_one_ends() {
    let s = server();
    let mut held: Vec<_> = (0..12)
        .map(|_| TcpStream::connect(s.address).unwrap())
        .collect();
    let mut extra = TcpStream::connect(s.address).unwrap();
    // 답 없이 닫힌다. 보낸 것이 있으면 RST로 보일 수도 있다.
    assert_eq!(extra.read(&mut [0; 1]).unwrap(), 0);
    held.clear();
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let mut stream = TcpStream::connect(s.address).unwrap();
        let _ = stream.write_all(b"GET / HTTP/1.1\r\n\r\n");
        let mut text = String::new();
        if stream.read_to_string(&mut text).is_ok() && text.starts_with("HTTP/1.1 404") {
            break;
        }
        assert!(Instant::now() < deadline);
    }
}

#[test]
fn stopping_closes_the_port() {
    let s = server();
    assert_eq!(s.mcp.status().unwrap().address, Some(s.address));
    assert_eq!(s.mcp.start(s.address).unwrap(), s.address);
    // 끄기 전에 이어진 연결도 답을 받지 못한다.
    let mut open = TcpStream::connect(s.address).unwrap();
    assert_eq!(s.modern("server/discover", json!({})).0, 200);
    s.mcp.stop();
    s.mcp.stop();
    assert_eq!(s.mcp.status().unwrap().address, None);
    let refused = TcpStream::connect(s.address).unwrap_err();
    assert_eq!(refused.kind(), ErrorKind::ConnectionRefused);
    let body = r#"{"jsonrpc":"2.0","id":1,"method":"initialize"}"#;
    let head = s.head(&[
        ("Authorization", &format!("Bearer {}", s.token)),
        ("Content-Type", "application/json"),
        ("Content-Length", &body.len().to_string()),
    ]);
    open.write_all(format!("{head}\r\n{body}").as_bytes())
        .unwrap();
    let mut text = String::new();
    let _ = open.read_to_string(&mut text);
    assert_eq!(text, "");
    // 같은 포트에 다시 켤 수 있다.
    assert_eq!(s.mcp.start(s.address).unwrap(), s.address);
    assert_eq!(s.modern("server/discover", json!({})).0, 200);
}

#[test]
fn other_networks_are_refused_and_failures_are_reported() {
    let s = server();
    for address in ["0.0.0.0:0", "192.168.0.10:0", "[::]:0"] {
        let result = s.mcp.start(address.parse().unwrap());
        assert!(matches!(result, Err(McpError::NotTailnet)), "{address}");
    }
    // 거절된 주소는 켜져 있던 서버를 끄지 않는다.
    assert_eq!(s.modern("server/discover", json!({})).0, 200);
    let other = server();
    let taken = other.mcp.start(s.address).unwrap_err();
    assert!(matches!(taken, McpError::Io(e) if e.kind() == ErrorKind::AddrInUse));
    assert_eq!(other.mcp.status().unwrap().address, None);
    let missing = Mcp::new("/nonexistent/weft.db".into(), Arc::new(Secrets::default()));
    let result = missing.start("127.0.0.1:0".parse().unwrap());
    assert!(matches!(result, Err(McpError::Store(_))));
}

struct Lines;
static LINES: Mutex<Vec<String>> = Mutex::new(Vec::new());

impl log::Log for Lines {
    fn enabled(&self, _: &log::Metadata) -> bool {
        true
    }
    fn log(&self, record: &log::Record) {
        LINES.lock().unwrap().push(record.args().to_string());
    }
    fn flush(&self) {}
}

#[test]
fn logs_hold_no_token_query_or_transcript() {
    let _ = log::set_logger(&Lines);
    log::set_max_level(log::LevelFilter::Trace);
    let s = server();
    let search = json!({ "name": "search_conversations", "arguments": { "query": "아무에게도" } });
    let (_, _, body) = s.modern("tools/call", search);
    let text = body["result"]["content"][0]["text"].as_str().unwrap();
    assert!(text.contains("c1"), "{text}");
    let bad = json!({ "name": "get_conversation", "arguments": { "아무에게도": 1 } });
    s.modern("tools/call", bad);
    s.modern("tools/call", json!({ "name": "아무에게도" }));
    let lines = LINES.lock().unwrap().join("\n");
    assert!(
        lines.contains("tool=search_conversations") && lines.contains("count=1"),
        "{lines}"
    );
    for secret in ["아무에게도", "점심", s.token.as_str(), "c1"] {
        assert!(!lines.contains(secret), "{secret}: {lines}");
    }
}

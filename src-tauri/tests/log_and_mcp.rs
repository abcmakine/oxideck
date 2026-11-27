// SPDX-License-Identifier: GPL-3.0-or-later
//! GCS log (tlog + events) and the read-only AI interface (MCP).

use std::io::{Read, Write};
use std::net::{TcpStream, UdpSocket};
use std::sync::Arc;
use std::time::Duration;

use mavlink::MavHeader;
use mavlink::dialects::common::{
    HEARTBEAT_DATA, MavAutopilot, MavMessage, MavModeFlag, MavState, MavType,
};
use oxideck::mcp::{self, Context};
use oxideck::recorder::{self, Recorder};
use oxideck::telemetry::TelemetrySource;
use serde_json::{Value, json};

fn heartbeat() -> MavMessage {
    MavMessage::HEARTBEAT(HEARTBEAT_DATA {
        custom_mode: 0,
        mavtype: MavType::MAV_TYPE_QUADROTOR,
        autopilot: MavAutopilot::MAV_AUTOPILOT_GENERIC,
        base_mode: MavModeFlag::empty(),
        system_status: MavState::MAV_STATE_STANDBY,
        mavlink_version: 3,
    })
}

/// Tests that change `OXIDECK_LOG_DIR` (process-wide) take this lock.
static ENV_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn temp_dir(name: &str) -> std::path::PathBuf {
    let d = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("oxideck-test-{name}"));
    let _ = std::fs::remove_dir_all(&d);
    d
}

#[test]
fn file_stamp_is_a_utc_calendar_time() {
    assert_eq!(recorder::stamp(0), "1970-01-01_00-00-00");
    assert_eq!(recorder::stamp(1_794_515_405), "2026-11-12_20-30-05");
}

#[test]
fn recorder_writes_a_tlog_that_reads_back() {
    let dir = temp_dir("rec");
    let path = {
        let mut r = Recorder::start(&dir).unwrap();
        let h = MavHeader {
            system_id: 1,
            component_id: 1,
            sequence: 7,
        };
        for _ in 0..3 {
            r.message(h, &heartbeat());
        }
        r.path().to_path_buf()
    };
    let data = std::fs::read(&path).unwrap();
    // 8-byte big-endian time, then a MAVLink 2 packet.
    assert_eq!(data[8], 0xFD);
    let t = u64::from_be_bytes(data[..8].try_into().unwrap());
    assert!(t > 1_700_000_000_000_000, "timestamp {t}");
    let s = recorder::summarize(&path).unwrap();
    assert_eq!(s, vec![("HEARTBEAT".to_string(), 3)]);
    let logs = recorder::list_logs(&dir);
    assert_eq!(logs.len(), 1);
    assert!(logs[0].bytes > 0);
}

#[test]
fn udp_session_records_received_and_sent_messages() {
    let _env = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = temp_dir("udp");
    // SAFETY of the test: env is process-wide; this test is the only one
    // using OXIDECK_LOG_DIR.
    unsafe { std::env::set_var("OXIDECK_LOG_DIR", &dir) };
    let vehicle = UdpSocket::bind("127.0.0.1:0").unwrap();
    let mut src = oxideck::mavlink_link::MavlinkSource::bind("127.0.0.1:0").unwrap();
    let mut pkt = Vec::new();
    mavlink::write_v2_msg(
        &mut pkt,
        MavHeader {
            system_id: 1,
            component_id: 1,
            sequence: 0,
        },
        &heartbeat(),
    )
    .unwrap();
    vehicle.send_to(&pkt, src.local_addr().unwrap()).unwrap();
    std::thread::sleep(Duration::from_millis(50));
    let _ = src.step(0.01); // receives, then sends the GCS heartbeat
    let _ = src.drain_events();
    drop(src);
    unsafe { std::env::remove_var("OXIDECK_LOG_DIR") };
    let logs = recorder::list_logs(&dir);
    assert_eq!(logs.len(), 1, "{logs:?}");
    let s = recorder::summarize(&dir.join(&logs[0].name)).unwrap();
    // Vehicle heartbeat received + GCS heartbeat sent, and the parameter
    // list asked for as soon as the vehicle was seen.
    assert!(s.contains(&("HEARTBEAT".to_string(), 2)), "{s:?}");
    assert!(s.contains(&("PARAM_REQUEST_LIST".to_string(), 1)), "{s:?}");
    let events =
        std::fs::read_to_string(dir.join(logs[0].name.replace(".tlog", ".events.txt"))).unwrap();
    assert!(events.contains("Link"), "{events}");
}

struct Fake;

impl Context for Fake {
    fn status(&self) -> Value {
        json!({"armed": false, "mode": "Stabilize"})
    }
    fn events(&self, n: usize) -> Value {
        json!(
            (0..n.min(3))
                .map(|i| format!("event {i}"))
                .collect::<Vec<_>>()
        )
    }
    fn params(&self) -> Value {
        json!([{"name": "RTL_RETURN_ALT", "value": 10.0}])
    }
    fn logs(&self) -> Value {
        json!({"logs": []})
    }
    fn log_summary(&self, name: &str) -> Result<Value, String> {
        Err(format!("no log {name}"))
    }
}

fn rpc(method: &str, params: Value) -> Value {
    json!({"jsonrpc": "2.0", "id": 1, "method": method, "params": params})
}

#[test]
fn mcp_initialize_and_tools_are_read_only() {
    let init = mcp::handle(
        &Fake,
        &rpc("initialize", json!({"protocolVersion": "2025-06-18"})),
    )
    .unwrap();
    assert_eq!(init["result"]["protocolVersion"], mcp::PROTOCOL_VERSION);
    assert!(init["result"]["capabilities"]["tools"].is_object());

    let list = mcp::handle(&Fake, &rpc("tools/list", json!({}))).unwrap();
    let names: Vec<&str> = list["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap())
        .collect();
    assert_eq!(names.len(), 7);
    assert!(names.contains(&"get_flight_status"));
    for n in &names {
        for verb in [
            "arm",
            "set_mode",
            "set_param",
            "upload",
            "command",
            "reboot",
        ] {
            assert!(!n.contains(verb), "tool `{n}` looks like a command");
        }
    }

    let st = mcp::handle(
        &Fake,
        &rpc(
            "tools/call",
            json!({"name": "get_vehicle_status", "arguments": {}}),
        ),
    )
    .unwrap();
    let text = st["result"]["content"][0]["text"].as_str().unwrap();
    assert!(text.contains("Stabilize"));

    let bad = mcp::handle(&Fake, &rpc("tools/call", json!({"name": "arm_vehicle"}))).unwrap();
    assert_eq!(bad["result"]["isError"], true);
}

#[test]
fn notifications_get_no_reply_and_unknown_methods_an_error() {
    let n = json!({"jsonrpc": "2.0", "method": "notifications/initialized"});
    assert!(mcp::handle(&Fake, &n).is_none());
    let e = mcp::handle(&Fake, &rpc("resources/list", json!({}))).unwrap();
    assert_eq!(e["error"]["code"], -32601);
}

fn post(port: u16, body: &str, origin: Option<&str>) -> (String, String) {
    let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
    let o = origin.map_or(String::new(), |o| format!("Origin: {o}\r\n"));
    write!(
        s,
        "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Type: application/json\r\nAccept: application/json, text/event-stream\r\n{o}Content-Length: {}\r\n\r\n{body}",
        body.len()
    )
    .unwrap();
    let mut out = String::new();
    s.read_to_string(&mut out).unwrap();
    let (head, body) = out.split_once("\r\n\r\n").unwrap_or((&out, ""));
    (
        head.lines().next().unwrap_or("").to_string(),
        body.to_string(),
    )
}

#[test]
fn mcp_over_http_on_localhost_refuses_foreign_origins() {
    let port = mcp::spawn(Arc::new(Fake), 0).unwrap();
    let (status, body) = post(port, &rpc("tools/list", json!({})).to_string(), None);
    assert!(status.contains("200"), "{status}");
    assert!(body.contains("get_vehicle_status"));
    let (status, _) = post(
        port,
        &json!({"jsonrpc": "2.0", "method": "notifications/initialized"}).to_string(),
        Some("http://localhost:3000"),
    );
    assert!(status.contains("202"), "{status}");
    let (status, _) = post(
        port,
        &rpc("tools/list", json!({})).to_string(),
        Some("https://evil.example"),
    );
    assert!(status.contains("403"), "{status}");
}

#[test]
fn a_stalled_mcp_client_does_not_hold_the_next_request() {
    let port = mcp::spawn(Arc::new(Fake), 0).unwrap();
    // Connects and sends half a request, then nothing.
    let mut stalled = TcpStream::connect(("127.0.0.1", port)).unwrap();
    stalled.write_all(b"POST /mcp HTTP/1.1\r\n").unwrap();
    std::thread::sleep(std::time::Duration::from_millis(50));
    let t = std::time::Instant::now();
    let (status, body) = post(port, &rpc("tools/list", json!({})).to_string(), None);
    assert!(status.contains("200"), "{status}");
    assert!(body.contains("get_vehicle_status"));
    assert!(
        t.elapsed() < std::time::Duration::from_secs(2),
        "waited {:?} behind the stalled client",
        t.elapsed()
    );
    drop(stalled);
}

#[test]
fn only_exact_loopback_origins_are_local() {
    for ok in [
        None,
        Some("http://localhost"),
        Some("http://localhost:3000"),
        Some("http://127.0.0.1:7845"),
        Some("http://[::1]:8080"),
    ] {
        assert!(mcp::origin_ok(ok), "{ok:?}");
    }
    for bad in [
        "http://localhost.evil.com",
        "http://127.0.0.1.evil.com",
        "https://evil.example",
        "http://evil.example/localhost",
    ] {
        assert!(!mcp::origin_ok(Some(bad)), "{bad}");
    }
}

/// Hardware check: Oxipilot firmware on `OXIDECK_TEST_PORT` (e.g. COM7).
#[test]
#[ignore = "needs a board running Oxipilot firmware; set OXIDECK_TEST_PORT"]
fn serial_session_with_a_board_is_recorded() {
    let port = std::env::var("OXIDECK_TEST_PORT").unwrap_or_else(|_| "COM7".into());
    let mut src = oxideck::mavlink_link::MavlinkSource::open_serial(&port).expect("open port");
    let mut events = src.drain_events();
    for _ in 0..150 {
        let _ = src.step(0.02);
        events.extend(src.drain_events());
        std::thread::sleep(Duration::from_millis(20));
    }
    drop(src);
    for e in &events {
        println!("{:?} {}", e.kind, e.text);
    }
    assert!(
        events.iter().any(|e| e.text.starts_with("GCS log:")),
        "no log opened"
    );
}

#[test]
fn arming_is_refused_while_the_gcs_log_is_not_recording() {
    let _env = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    // A log directory that cannot be created: a file is in the way.
    let blocker = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("oxideck-not-a-dir");
    std::fs::write(&blocker, b"x").unwrap();
    // SAFETY of the test: env is process-wide; restored below.
    unsafe { std::env::set_var("OXIDECK_LOG_DIR", blocker.join("logs")) };
    let mut src = oxideck::mavlink_link::MavlinkSource::bind("127.0.0.1:0").unwrap();
    unsafe { std::env::remove_var("OXIDECK_LOG_DIR") };
    let f = src.step(0.01);
    assert!(!f.logging);
    let e = src.command(oxideck::telemetry::Command::Arm).unwrap_err();
    assert!(e.contains("GCS log"), "{e}");
    // Disarm is never blocked by the interlock (here: no vehicle yet).
    let d = src
        .command(oxideck::telemetry::Command::Disarm)
        .unwrap_err();
    assert!(!d.contains("GCS log"), "{d}");
}

/// A context whose operator enabled bench commands.
struct Bench(std::sync::Mutex<Vec<String>>);

impl Context for Bench {
    fn status(&self) -> Value {
        json!({})
    }
    fn events(&self, _n: usize) -> Value {
        json!([])
    }
    fn params(&self) -> Value {
        json!([])
    }
    fn logs(&self) -> Value {
        json!({})
    }
    fn log_summary(&self, name: &str) -> Result<Value, String> {
        Err(format!("no log {name}"))
    }
    fn commands_enabled(&self) -> bool {
        true
    }
    fn command(&self, args: &Value) -> Result<Value, String> {
        self.0
            .lock()
            .unwrap()
            .push(args["command"].as_str().unwrap_or("").to_string());
        Ok(json!({"sent": args["command"]}))
    }
}

#[test]
fn mcp_commands_exist_only_when_the_operator_enabled_them() {
    // Default: the tool is neither listed nor callable.
    let call = rpc(
        "tools/call",
        json!({"name": "send_command", "arguments": {"command": "arm"}}),
    );
    let refused = mcp::handle(&Fake, &call).unwrap();
    assert_eq!(refused["result"]["isError"], true);

    let bench = Bench(std::sync::Mutex::new(Vec::new()));
    let list = mcp::handle(&bench, &rpc("tools/list", json!({}))).unwrap();
    let names: Vec<&str> = list["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap())
        .collect();
    assert!(names.contains(&"send_command"));
    let sent = mcp::handle(&bench, &call).unwrap();
    assert!(sent["result"]["isError"].is_null());
    assert_eq!(*bench.0.lock().unwrap(), ["arm"]);
}

#[test]
fn the_log_folder_has_a_fallback_next_to_the_executable() {
    let _guard = ENV_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let saved = std::env::var_os("OXIDECK_LOG_DIR");
    // SAFETY: tests that touch the environment hold ENV_LOCK.
    unsafe { std::env::remove_var("OXIDECK_LOG_DIR") };
    let all = oxideck::recorder::log_dir_candidates();
    let exe_dir = std::env::current_exe()
        .unwrap()
        .parent()
        .unwrap()
        .to_path_buf();
    assert_eq!(all.last().unwrap(), &exe_dir.join("logs"));
    assert!(
        all.len() >= 2,
        "Documents first, then next to the executable"
    );
    unsafe { std::env::set_var("OXIDECK_LOG_DIR", "x") };
    assert_eq!(
        oxideck::recorder::log_dir_candidates(),
        [std::path::PathBuf::from("x")]
    );
    match saved {
        Some(v) => unsafe { std::env::set_var("OXIDECK_LOG_DIR", v) },
        None => unsafe { std::env::remove_var("OXIDECK_LOG_DIR") },
    }
}

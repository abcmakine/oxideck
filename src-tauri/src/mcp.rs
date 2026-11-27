// SPDX-License-Identifier: GPL-3.0-or-later
//! AI interface: a read-only Model Context Protocol (MCP) server.
//!
//! An AI assistant (an MCP client) can read the ground station's live
//! state, event log, vehicle parameters and stored GCS logs. By default it
//! **cannot command the vehicle**: there is no tool that arms, changes
//! mode or sets a parameter.
//!
//! Bench commands are an opt-in of the operator: when OxiDeck is started
//! with `OXIDECK_MCP_COMMANDS=1` one more tool, `send_command`, appears
//! (arm, disarm, forced disarm, Stop motors, mode, take-off, land,
//! parameter set, save, parameter read,
//! gyro and accelerometer calibration; the list is in the tool's
//! description). It is meant for bench work with the propellers off; every
//! use is written to the event log as "AI (MCP)". There is deliberately no
//! motor test and no mission upload, and a command passes the same checks
//! as one from the window (GCS log interlock, parameters loaded, the
//! flight's gate). Commanding a flying aircraft through an AI would need a
//! per-command confirmation by the operator; that is not built.
//!
//! Transport: MCP "Streamable HTTP" with plain JSON responses, on
//! `127.0.0.1` only (default port 7845, `OXIDECK_MCP_PORT` overrides).
//! Requests with a non-local `Origin` are refused (DNS rebinding).
//! The JSON-RPC handling ([`handle`]) is independent of the network so it
//! can be tested directly.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

/// MCP protocol revision implemented.
pub const PROTOCOL_VERSION: &str = "2025-06-18";
/// Default TCP port.
pub const DEFAULT_PORT: u16 = 7845;

/// What the MCP tools can read. Implemented by the app over its hub.
pub trait Context: Send + Sync {
    /// Live vehicle state (the latest telemetry frame) as JSON.
    fn status(&self) -> Value;
    /// The last `n` GCS events as JSON.
    fn events(&self, n: usize) -> Value;
    /// The autopilot's parameters received so far as JSON.
    fn params(&self) -> Value;
    /// The parameters of another component of the vehicle as JSON (for
    /// the OSD, component 157, decoded into its layout).
    fn component_params(&self, _component: u8) -> Value {
        Value::Null
    }
    /// The pre-flight checklist as JSON.
    fn preflight(&self) -> Value {
        Value::Null
    }
    /// The fly view's state as JSON (`FlyStatus`): height, battery,
    /// `RC_NEED`, `TKO_ALT_MAX`, Stop motors, the Bluetooth LE link.
    fn flight(&self) -> Value {
        Value::Null
    }
    /// Stored GCS logs as JSON.
    fn logs(&self) -> Value;
    /// Message counts of one stored log, by file name.
    fn log_summary(&self, name: &str) -> Result<Value, String>;
    /// Whether the operator enabled bench commands for this run.
    fn commands_enabled(&self) -> bool {
        false
    }
    /// Logs a request that took long (the app writes a GCS event).
    fn slow(&self, _text: String) {}
    /// Sends one bench command (`send_command`); only called when
    /// [`Context::commands_enabled`] is true.
    ///
    /// # Errors
    /// The command is unknown, its arguments are wrong, or the ground
    /// station refused to send it.
    fn command(&self, _args: &Value) -> Result<Value, String> {
        Err("commands are not enabled".into())
    }
}

fn tools(commands: bool) -> Value {
    let no_args = json!({"type": "object", "properties": {}});
    let mut list = json!([
        {
            "name": "get_vehicle_status",
            "description": "Live state of the connected vehicle: link, armed, flight mode, attitude (rad), position NED (m), velocity, battery, critical flag and the last vehicle message. Read-only.",
            "inputSchema": no_args
        },
        {
            "name": "get_events",
            "description": "Most recent ground-station events (connection, mode and arming changes, failsafes, refused commands, vehicle messages). Read-only.",
            "inputSchema": {
                "type": "object",
                "properties": {"limit": {"type": "integer", "minimum": 1, "maximum": 500, "description": "How many events, newest last (default 50)."}}
            }
        },
        {
            "name": "get_parameters",
            "description": "Vehicle parameters as last reported over MAVLink (name, value, index): the autopilot's by default. With `component`, that component's table instead, kept apart from the autopilot's (state NotRequested / Waiting / NoAnswer / Loading / Complete, received/total, params, unsaved names); component 157 is the analog OSD, returned decoded: status, video standard, font, rows, and per element (OSD_*_POS) shown, column, row, the row drawn on NTSC, label, sample text and footprint. A component's list is read only after it was asked for (the Video / OSD page, or send_command request_params with the component). Read-only.",
            "inputSchema": {
                "type": "object",
                "properties": {"component": {"type": "integer", "minimum": 1, "maximum": 255, "description": "MAVLink component of the vehicle (157: OSD). Omit for the autopilot."}}
            }
        },
        {
            "name": "get_preflight_checklist",
            "description": "The pre-flight checklist as the VEHICLE Summary card shows it: each item (link, GCS log, parameters, boot, firmware, parameter storage, load, calibration, RC, switches, throttle, level, motor outputs, estimator, compliance, battery, the vehicle's own checks) with state Ready / NotReady / Unknown and the reason; the list is Ready only when every item is. Read-only.",
            "inputSchema": no_args
        },
        {
            "name": "get_flight_status",
            "description": "The fly view's state besides the frame: armed, mode, the reported height (LOCAL_POSITION_NED) and its age, battery, RC_NEED and TKO_ALT_MAX as the vehicle reports them (TKO_ALT_MAX is the height takeoff climbs to when no height_m is given), whether the parameter list is complete, whether Stop motors is repeating its forced disarm (stopping_motors), and the Bluetooth LE link's measurements (link, null on serial and UDP). null without a MAVLink source. Read-only.",
            "inputSchema": no_args
        },
        {
            "name": "list_logs",
            "description": "Stored ground-station logs (.tlog, one per connection), newest first. Read-only.",
            "inputSchema": no_args
        },
        {
            "name": "summarize_log",
            "description": "Message counts of one stored .tlog (by MAVLink message name), to check what was received and sent in a session. Read-only.",
            "inputSchema": {
                "type": "object",
                "properties": {"name": {"type": "string", "description": "File name from list_logs."}},
                "required": ["name"]
            }
        }
    ]);
    if commands && let Some(a) = list.as_array_mut() {
        a.push(json!({
            "name": "send_command",
            "description": "Bench only (propellers off), enabled by the operator with OXIDECK_MCP_COMMANDS=1. Sends one command to the vehicle; the vehicle's answer (accepted, denied and why) appears in get_events. Commands: arm, disarm, force_disarm (one forced disarm: the motors stop even in the air), stop_motors (forced disarm repeated every 100 ms while the vehicle reports armed, every 500 ms after 2 s, at most 30 s; follow it with get_flight_status), set_mode (mode), takeoff (NAV_TAKEOFF once; height_m, default the vehicle's TKO_ALT_MAX; the vehicle must be armed and on the ground), land (NAV_LAND once), set_param (name, value; with component, a parameter of that component: for the OSD, component 157, either the packed value or column, row and shown), save_params (the board restarts; it stores the OSD settings too), request_params (with component: that component's list, e.g. 157), calibrate_gyro, calibrate_accel.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "command": {"type": "string"},
                    "height_m": {"type": "number", "description": "For takeoff: height above the ground the vehicle stands on, m (default: the vehicle's TKO_ALT_MAX)."},
                    "mode": {"type": "string", "description": "For set_mode: Manual, Stabilize, AltHold, PositionHold, Mission, Return, Land."},
                    "name": {"type": "string", "description": "For set_param: parameter name."},
                    "value": {"type": "number", "description": "For set_param: new value (an OSD position packed as shown*1024 + row*32 + column)."},
                    "component": {"type": "integer", "minimum": 1, "maximum": 255, "description": "For set_param and request_params: another component of the vehicle (157: OSD). Omit for the autopilot."},
                    "column": {"type": "integer", "minimum": 0, "maximum": 29, "description": "For set_param on component 157 without value: element column."},
                    "row": {"type": "integer", "minimum": 0, "maximum": 15, "description": "For set_param on component 157 without value: element row (PAL rows; on NTSC a row past 12 is drawn on 12)."},
                    "shown": {"type": "boolean", "description": "For set_param on component 157 without value: drawn or hidden (default true)."}
                },
                "required": ["command"]
            }
        }));
    }
    list
}

fn text(v: &Value) -> Value {
    json!({"content": [{"type": "text", "text": v.to_string()}]})
}

fn call(ctx: &dyn Context, params: &Value) -> Value {
    let name = params.get("name").and_then(Value::as_str).unwrap_or("");
    let args = params.get("arguments").cloned().unwrap_or(json!({}));
    let result = match name {
        "get_vehicle_status" => Ok(ctx.status()),
        "get_events" => {
            let n = args
                .get("limit")
                .and_then(Value::as_u64)
                .map_or(50, |n| usize::try_from(n.clamp(1, 500)).unwrap_or(50));
            Ok(ctx.events(n))
        }
        "get_parameters" => match args.get("component").map(Value::as_u64) {
            None => Ok(ctx.params()),
            Some(Some(c)) if (1..=255).contains(&c) => {
                Ok(ctx.component_params(u8::try_from(c).unwrap_or(1)))
            }
            Some(_) => Err("`component` must be 1..255".into()),
        },
        "get_preflight_checklist" => Ok(ctx.preflight()),
        "get_flight_status" => Ok(ctx.flight()),
        "list_logs" => Ok(ctx.logs()),
        "summarize_log" => match args.get("name").and_then(Value::as_str) {
            Some(n) => ctx.log_summary(n),
            None => Err("missing argument `name`".into()),
        },
        "send_command" if ctx.commands_enabled() => ctx.command(&args),
        other => Err(format!("unknown tool `{other}`")),
    };
    match result {
        Ok(v) => text(&v),
        Err(e) => json!({"content": [{"type": "text", "text": e}], "isError": true}),
    }
}

/// Handles one JSON-RPC message; `None` for notifications (no reply).
#[must_use]
pub fn handle(ctx: &dyn Context, req: &Value) -> Option<Value> {
    let id = req.get("id").cloned()?;
    let method = req.get("method").and_then(Value::as_str).unwrap_or("");
    let params = req.get("params").cloned().unwrap_or(json!({}));
    let result = match method {
        "initialize" => json!({
            "protocolVersion": PROTOCOL_VERSION,
            "capabilities": {"tools": {"listChanged": false}},
            "serverInfo": {"name": "oxideck", "title": "OxiDeck ground station (read-only)", "version": env!("CARGO_PKG_VERSION")},
            "instructions": "Read-only access to the OxiDeck ground station: live vehicle state, events, parameters and stored ground-station logs. No tool commands the vehicle."
        }),
        "ping" => json!({}),
        "tools/list" => json!({"tools": tools(ctx.commands_enabled())}),
        "tools/call" => call(ctx, &params),
        _ => {
            return Some(json!({
                "jsonrpc": "2.0",
                "id": id,
                "error": {"code": -32601, "message": format!("method not found: {method}")}
            }));
        }
    };
    Some(json!({"jsonrpc": "2.0", "id": id, "result": result}))
}

/// A local origin or none (non-browser clients send none). The host must be
/// exactly a loopback name: `http://localhost.evil.com` is not local.
#[must_use]
pub fn origin_ok(origin: Option<&str>) -> bool {
    origin.is_none_or(|o| {
        let rest = o.split_once("://").map_or(o, |(_, r)| r);
        let authority = rest.split('/').next().unwrap_or("");
        let host = if let Some(v6) = authority.strip_prefix('[') {
            v6.split(']').next().unwrap_or("")
        } else {
            authority.split(':').next().unwrap_or("")
        };
        matches!(host, "127.0.0.1" | "localhost" | "::1")
    })
}

fn respond(stream: &mut TcpStream, status: &str, body: &str) {
    let _ = write!(
        stream,
        "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
}

/// A request that takes this long is logged ([`Context::slow`]).
const SLOW_REQUEST: Duration = Duration::from_millis(100);

fn serve_one(ctx: &dyn Context, mut stream: TcpStream) {
    let Ok(clone) = stream.try_clone() else {
        return;
    };
    let mut reader = BufReader::new(clone);
    let mut line = String::new();
    if reader.read_line(&mut line).is_err() {
        return;
    }
    let mut parts = line.split_whitespace();
    let (method, path) = (parts.next().unwrap_or(""), parts.next().unwrap_or(""));
    let (mut length, mut origin) = (0usize, None::<String>);
    loop {
        let mut h = String::new();
        if reader.read_line(&mut h).is_err() || h == "\r\n" || h.is_empty() {
            break;
        }
        let lower = h.to_ascii_lowercase();
        if let Some(v) = lower.strip_prefix("content-length:") {
            length = v.trim().parse().unwrap_or(0);
        } else if lower.starts_with("origin:") {
            origin = Some(h[7..].trim().to_string());
        }
    }
    // Read the whole body before answering anything: closing with unread
    // data makes Windows reset the connection.
    let mut body = vec![0u8; length.min(1 << 20)];
    if reader.read_exact(&mut body).is_err() {
        return;
    }
    if !origin_ok(origin.as_deref()) {
        respond(
            &mut stream,
            "403 Forbidden",
            r#"{"error":"non-local origin"}"#,
        );
        return;
    }
    if path != "/mcp" {
        respond(&mut stream, "404 Not Found", r#"{"error":"use /mcp"}"#);
        return;
    }
    if method != "POST" {
        // No server-initiated stream: GET is not offered (allowed by MCP).
        respond(
            &mut stream,
            "405 Method Not Allowed",
            r#"{"error":"POST only"}"#,
        );
        return;
    }
    let reply = match serde_json::from_slice::<Value>(&body) {
        Ok(Value::Array(batch)) => {
            let out: Vec<Value> = batch.iter().filter_map(|r| handle(ctx, r)).collect();
            (!out.is_empty()).then_some(Value::Array(out))
        }
        Ok(req) => {
            let t = Instant::now();
            let out = handle(ctx, &req);
            let took = t.elapsed();
            if took >= SLOW_REQUEST {
                let what = req
                    .pointer("/params/name")
                    .or_else(|| req.get("method"))
                    .and_then(Value::as_str)
                    .unwrap_or("?");
                ctx.slow(format!("slow: MCP {what} took {} ms", took.as_millis()));
            }
            out
        }
        Err(_) => Some(
            json!({"jsonrpc": "2.0", "id": null, "error": {"code": -32700, "message": "parse error"}}),
        ),
    };
    match reply {
        Some(v) => respond(&mut stream, "200 OK", &v.to_string()),
        // Notifications and responses are acknowledged without a body.
        None => {
            let _ = write!(
                stream,
                "HTTP/1.1 202 Accepted\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
            );
            let _ = stream.flush();
        }
    }
}

/// Serves MCP on `127.0.0.1:port` in a background thread.
///
/// # Errors
/// The port cannot be bound.
pub fn spawn(ctx: Arc<dyn Context>, port: u16) -> std::io::Result<u16> {
    let listener = TcpListener::bind(("127.0.0.1", port))?;
    let bound = listener.local_addr()?.port();
    std::thread::Builder::new()
        .name("mcp".into())
        .spawn(move || {
            for stream in listener.incoming().flatten() {
                // Each connection on its own thread: a slow or stalled one
                // never holds the next.
                let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
                let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));
                let ctx = Arc::clone(&ctx);
                // No thread: the connection closes unanswered.
                let _ = std::thread::Builder::new()
                    .name("mcp-request".into())
                    .spawn(move || {
                        let t = Instant::now();
                        serve_one(ctx.as_ref(), stream);
                        let took = t.elapsed();
                        if took >= SLOW_REQUEST {
                            ctx.slow(format!(
                                "slow: MCP connection took {} ms from accept to answer",
                                took.as_millis()
                            ));
                        }
                    });
            }
        })?;
    Ok(bound)
}

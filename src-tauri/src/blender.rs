use serde_json::{json, Value};
use std::{
    io::{self, BufRead, BufReader, Read, Write},
    net::{Ipv4Addr, SocketAddr, TcpStream},
    time::Duration,
};

const ADDRESS: SocketAddr = SocketAddr::new(std::net::IpAddr::V4(Ipv4Addr::LOCALHOST), 9876);
const MAX_RESPONSE: u64 = 256 * 1024;
const SCENE: &str = r#"
import bpy
scene = bpy.context.scene
result = {
    "name": scene.name,
    "file": bpy.data.filepath,
    "frame": scene.frame_current,
    "mode": bpy.context.mode,
    "object_count": len(scene.objects),
    "objects": [
        {"name": obj.name, "type": obj.type, "location": list(obj.location),
         "dimensions": list(obj.dimensions), "visible": obj.visible_get()}
        for obj in list(scene.objects)[:100]
    ],
}
"#;

pub(super) fn check_connection() -> super::Result<()> {
    connect().map(drop)
}

fn connect() -> super::Result<TcpStream> {
    TcpStream::connect_timeout(&ADDRESS, Duration::from_secs(2)).map_err(|error| {
        format!("Blender MCP is unavailable at {ADDRESS}. Start the Blender add-on and try again. ({error})")
    })
}

fn execute(code: &str, timeout: Duration) -> super::Result<Value> {
    let mut stream = connect()?;
    stream.set_read_timeout(Some(timeout)).map_err(super::err)?;
    stream
        .set_write_timeout(Some(Duration::from_secs(5)))
        .map_err(super::err)?;
    let mut request = serde_json::to_vec(&json!({
        "type": "execute", "code": code, "strict_json": true
    }))
    .map_err(super::err)?;
    request.push(0);
    stream.write_all(&request).map_err(super::err)?;
    let mut response = Vec::new();
    BufReader::new(stream)
        .take(MAX_RESPONSE + 1)
        .read_until(0, &mut response)
        .map_err(|error| format!("Blender did not return a complete reply: {error}"))?;
    if response.len() as u64 > MAX_RESPONSE {
        return Err(
            "Blender's reply exceeded the tool's output limit. Request a smaller result.".into(),
        );
    }
    if response.pop() != Some(0) {
        return Err("Blender closed the connection without a complete Blender Lab reply.".into());
    }
    let reply: Value = serde_json::from_slice(&response).map_err(super::err)?;
    if reply["status"] == "ok" {
        Ok(reply)
    } else {
        Err(reply["message"]
            .as_str()
            .unwrap_or("Blender reported an error.")
            .to_owned())
    }
}

fn scene_tool() -> Value {
    json!({
        "name": "get_scene_info",
        "description": "Read the scene, open file, frame and up to 100 object names, types, locations, dimensions and viewport visibility in the running Blender instance.",
        "inputSchema": {"type": "object", "properties": {}, "additionalProperties": false},
        "annotations": {"readOnlyHint": true, "openWorldHint": false}
    })
}

fn edit_tool() -> Value {
    json!({
        "name": "execute_blender_code",
        "description": "Run Python using bpy inside the live Blender scene. Assign a small JSON-serializable dictionary to result. Inspect the scene first and preserve unrelated objects.",
        "inputSchema": {
            "type": "object",
            "properties": {"code": {"type": "string", "minLength": 1, "maxLength": 48000}},
            "required": ["code"],
            "additionalProperties": false
        },
        "annotations": {"readOnlyHint": false, "destructiveHint": true, "openWorldHint": true}
    })
}

fn dispatch(message: &Value) -> Option<Value> {
    let id = message.get("id")?;
    let response = |result: Value| json!({"jsonrpc": "2.0", "id": id, "result": result});
    let error = |code: i32, message: &str| {
        json!({"jsonrpc": "2.0", "id": id, "error": {
            "code": code, "message": message
        }})
    };
    let data = &message["params"];
    Some(match message["method"].as_str() {
        Some("initialize") => response(json!({
            "protocolVersion": match data["protocolVersion"].as_str() {
                Some(version @ ("2024-11-05" | "2025-03-26" | "2025-06-18" | "2025-11-25")) => version,
                _ => "2025-06-18"
            },
            "capabilities": {"tools": {}},
            "serverInfo": {"name": "spiral-blender", "version": env!("CARGO_PKG_VERSION")}
        })),
        Some("ping") => response(json!({})),
        Some("tools/list") => response(json!({"tools": [scene_tool(), edit_tool()]})),
        Some("tools/call") => {
            let result = match data["name"].as_str() {
                Some("get_scene_info") => execute(SCENE, Duration::from_secs(10)),
                Some("execute_blender_code") => match data["arguments"]["code"].as_str() {
                    Some(code) if !code.trim().is_empty() && code.len() <= 48_000 => {
                        execute(code, Duration::from_secs(90))
                    }
                    _ => return Some(error(-32602, "Provide Blender Python code up to 48 KB.")),
                },
                _ => return Some(error(-32602, "Unknown Blender tool.")),
            };
            let (text, is_error) = match result {
                Ok(value) => (value.to_string(), false),
                Err(error) => (error, true),
            };
            response(json!({"content": [{"type": "text", "text": text}], "isError": is_error}))
        }
        _ => error(-32601, "Method not found."),
    })
}

pub(super) fn serve() -> io::Result<()> {
    let mut output = io::stdout().lock();
    for line in io::stdin().lock().lines() {
        let line = line?;
        let response = match serde_json::from_str::<Value>(&line) {
            Ok(request) => dispatch(&request),
            Err(_) => Some(json!({"jsonrpc": "2.0", "id": null, "error": {
                "code": -32700, "message": "Invalid JSON."
            }})),
        };
        if let Some(response) = response {
            serde_json::to_writer(&mut output, &response)?;
            writeln!(output)?;
            output.flush()?;
        }
    }
    Ok(())
}

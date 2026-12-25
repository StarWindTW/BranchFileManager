//! `branchfile --mcp`: a Model Context Protocol server on stdin/stdout.
//!
//! It holds no files and no state. Every tool call is passed to the running
//! app through the loopback bridge, so the app is the only thing that ever
//! looks at the user's folders. Messages are one JSON object per line.
use crate::{launch, tools};
use serde_json::{Value, json};
use std::{
    io::{self, BufRead, Write},
    path::Path,
};

const VERSIONS: [&str; 3] = ["2025-06-18", "2025-03-26", "2024-11-05"];
const INSTRUCTIONS: &str = "Tools for finding files in the folder that is open in the Branchfile desktop app and showing them there. They only look at names, paths, sizes and times - never file contents - and cannot change, move, delete or run anything. If the app is not running, search_files and reveal_file start it with the folder the user used last; if there is none, it opens on its home page and the user has to pick a folder. search_files finds and (by default) shows the best match with a ripple; reveal_file shows a specific item; get_app_state tells you what is open and the current date.";

fn error(id: Value, code: i32, message: &str) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } })
}

/// Answers one message. `None` for notifications, which get no reply.
pub fn handle(
    message: &Value,
    call: &dyn Fn(&str, &Value) -> Result<tools::Out, String>,
) -> Option<Value> {
    if !message.is_object() {
        return Some(error(Value::Null, -32600, "invalid request"));
    }
    let id = message.get("id").cloned();
    let Some(method) = message["method"].as_str() else {
        // A stray response from the client: nothing to do.
        return id.map(|id| error(id, -32600, "invalid request"));
    };
    let id = id?;
    let params = &message["params"];
    let result = match method {
        "initialize" => {
            let asked = params["protocolVersion"].as_str().unwrap_or_default();
            let version = VERSIONS
                .iter()
                .find(|v| **v == asked)
                .unwrap_or(&VERSIONS[0]);
            json!({
                "protocolVersion": version,
                "capabilities": { "tools": { "listChanged": false } },
                "serverInfo": {
                    "name": "branchfile",
                    "title": "Branchfile",
                    "version": env!("CARGO_PKG_VERSION"),
                },
                "instructions": INSTRUCTIONS,
            })
        }
        "ping" => json!({}),
        "tools/list" => json!({ "tools": tools::definitions() }),
        "tools/call" => {
            let Some(name) = params["name"].as_str() else {
                return Some(error(id, -32602, "missing tool name"));
            };
            let known = tools::definitions()
                .as_array()
                .is_some_and(|t| t.iter().any(|t| t["name"] == name));
            if !known {
                return Some(error(id, -32602, &format!("unknown tool \"{name}\"")));
            }
            let arguments = match &params["arguments"] {
                Value::Null => json!({}),
                other => other.clone(),
            };
            match call(name, &arguments) {
                Ok(out) => json!({
                    "content": [{ "type": "text", "text": out.text }],
                    "structuredContent": out.data,
                    "isError": false,
                }),
                // A failed tool is reported inside the result so the model can read why.
                Err(e) => json!({ "content": [{ "type": "text", "text": e }], "isError": true }),
            }
        }
        other => return Some(error(id, -32601, &format!("method not found: {other}"))),
    };
    Some(json!({ "jsonrpc": "2.0", "id": id, "result": result }))
}

pub fn serve(
    input: impl BufRead,
    mut output: impl Write,
    data: &Path,
    app: &dyn launch::Starter,
) -> io::Result<()> {
    // The name the client gives in `initialize`, passed on to the window.
    let mut client = None;
    for line in input.lines() {
        let line = line?;
        // Some Windows hosts put a byte order mark in front of the first message.
        let line = line.trim_start_matches('\u{feff}');
        if line.trim().is_empty() {
            continue;
        }
        let reply = match serde_json::from_str::<Value>(line) {
            Ok(message) => {
                if message["method"] == "initialize" {
                    client = message["params"]["clientInfo"]["name"]
                        .as_str()
                        .map(str::to_owned);
                }
                handle(&message, &|name, arguments| {
                    let client = client.as_deref();
                    launch::call(data, app, launch::START_LIMIT, name, arguments, client)
                })
            }
            Err(_) => Some(error(Value::Null, -32700, "parse error")),
        };
        if let Some(reply) = reply {
            writeln!(output, "{reply}")?;
            output.flush()?;
        }
    }
    Ok(())
}

/// Entry point of `branchfile --mcp`. Returns the process exit code.
pub fn run() -> i32 {
    let data = match crate::workspace::state_dir() {
        Ok(d) => d,
        Err(e) => {
            eprintln!("branchfile --mcp: {e}");
            return 1;
        }
    };
    let input = io::stdin().lock();
    match serve(input, io::stdout().lock(), &data, &launch::ThisExe) {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("branchfile --mcp: {e}");
            1
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fake(name: &str, args: &Value) -> Result<tools::Out, String> {
        match name {
            "get_app_state" => Ok(tools::Out {
                text: "ok".into(),
                data: json!({"page": "files"}),
            }),
            _ => Err(format!("failed {args}")),
        }
    }
    fn ask(message: Value) -> Option<Value> {
        handle(&message, &fake)
    }

    #[::core::prelude::v1::test]
    fn initialize_negotiates_the_protocol_version() {
        let r = ask(json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-03-26","capabilities":{},"clientInfo":{"name":"t","version":"1"}}})).unwrap();
        assert_eq!(r["id"], 1);
        assert_eq!(r["result"]["protocolVersion"], "2025-03-26");
        assert_eq!(r["result"]["serverInfo"]["name"], "branchfile");
        assert!(r["result"]["capabilities"]["tools"].is_object());
        let r = ask(json!({"jsonrpc":"2.0","id":"a","method":"initialize","params":{"protocolVersion":"2099-01-01"}})).unwrap();
        assert_eq!(r["result"]["protocolVersion"], "2025-06-18");
        assert_eq!(r["id"], "a");
    }

    #[::core::prelude::v1::test]
    fn notifications_get_no_reply_and_unknown_methods_an_error() {
        assert!(ask(json!({"jsonrpc":"2.0","method":"notifications/initialized"})).is_none());
        assert_eq!(
            ask(json!({"jsonrpc":"2.0","id":2,"method":"ping"})).unwrap()["result"],
            json!({})
        );
        let r = ask(json!({"jsonrpc":"2.0","id":3,"method":"resources/list"})).unwrap();
        assert_eq!(r["error"]["code"], -32601);
        assert_eq!(ask(json!([1])).unwrap()["error"]["code"], -32600);
    }

    #[::core::prelude::v1::test]
    fn tools_are_listed_and_called() {
        let r = ask(json!({"jsonrpc":"2.0","id":4,"method":"tools/list"})).unwrap();
        let list = r["result"]["tools"].as_array().unwrap();
        assert_eq!(list.len(), 3);
        let r = ask(
            json!({"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"get_app_state"}}),
        )
        .unwrap();
        assert_eq!(r["result"]["isError"], false);
        assert_eq!(r["result"]["structuredContent"]["page"], "files");
        assert_eq!(r["result"]["content"][0]["type"], "text");
        let r = ask(json!({"jsonrpc":"2.0","id":6,"method":"tools/call","params":{"name":"search_files","arguments":{"query":"x"}}})).unwrap();
        assert_eq!(r["result"]["isError"], true);
        assert!(
            r["result"]["content"][0]["text"]
                .as_str()
                .unwrap()
                .contains("failed")
        );
        let r = ask(
            json!({"jsonrpc":"2.0","id":7,"method":"tools/call","params":{"name":"delete_file"}}),
        )
        .unwrap();
        assert_eq!(r["error"]["code"], -32602);
        let r = ask(json!({"jsonrpc":"2.0","id":8,"method":"tools/call","params":{}})).unwrap();
        assert_eq!(r["error"]["code"], -32602);
    }

    #[::core::prelude::v1::test]
    fn the_stdio_loop_survives_garbage_and_opens_nothing_for_harmless_requests() {
        let data = tempfile::tempdir().unwrap();
        struct NeverStart;
        impl launch::Starter for NeverStart {
            fn start(&self) -> io::Result<Box<dyn launch::Started>> {
                panic!("initialize, tools/list and get_app_state must not open a window")
            }
        }
        let input = "\u{feff}not json\n\n{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"tools/call\",\"params\":{\"name\":\"get_app_state\"}}\n{\"jsonrpc\":\"2.0\",\"id\":2,\"method\":\"ping\"}\n{\"jsonrpc\":\"2.0\",\"id\":3,\"method\":\"initialize\",\"params\":{}}\n{\"jsonrpc\":\"2.0\",\"id\":4,\"method\":\"tools/list\"}\n";
        let mut out = vec![];
        serve(input.as_bytes(), &mut out, data.path(), &NeverStart).unwrap();
        let lines: Vec<Value> = String::from_utf8(out)
            .unwrap()
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect();
        assert_eq!(lines.len(), 5);
        assert_eq!(lines[0]["error"]["code"], -32700);
        assert_eq!(lines[1]["result"]["isError"], false);
        assert_eq!(lines[1]["result"]["structuredContent"]["running"], false);
        assert_eq!(lines[2]["id"], 2);
    }
}

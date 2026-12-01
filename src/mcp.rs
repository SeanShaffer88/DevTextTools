//! Local MCP access to the in-memory text operations, over standard input and output.
use crate::agent_cli::{
    matching_tools, parse_pipeline, request_text_field, request_tool_id, tool_metadata,
};
use serde_json::{json, Value};
use std::io::{self, BufRead, Write};

const VERSION: &str = "2025-11-25";
const MAX_REQUEST: usize = 4 * 1024 * 1024;

pub(crate) fn serve(input: impl BufRead, mut output: impl Write) -> io::Result<()> {
    let mut input = input;
    let mut line = Vec::new();
    loop {
        line.clear();
        // A client cannot force unbounded memory use by omitting the newline.
        let n =
            std::io::Read::take(&mut input, MAX_REQUEST as u64 + 1).read_until(b'\n', &mut line)?;
        if n == 0 {
            return Ok(());
        }
        if n > MAX_REQUEST {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "MCP request exceeds 4 MiB.",
            ));
        }
        if let Some(response) = handle(&line) {
            writeln!(output, "{response}")?;
            output.flush()?;
        }
    }
}

fn handle(line: &[u8]) -> Option<Value> {
    let error = |id: &Value, code, message: &str| json!({"jsonrpc":"2.0","id":id,"error":{"code":code,"message":message}});
    let Ok(request) = serde_json::from_slice::<Value>(line) else {
        return Some(error(&Value::Null, -32700, "Invalid JSON."));
    };
    let id = request.get("id").unwrap_or(&Value::Null);
    let Some(method) = request["method"].as_str().filter(|_| {
        request["jsonrpc"] == "2.0" && (id.is_null() || id.is_number() || id.is_string())
    }) else {
        return Some(error(&Value::Null, -32600, "Invalid request."));
    };
    // Valid notifications have no response, including unknown notifications.
    request.get("id")?;
    let params = &request["params"];
    let result = match method {
        "initialize" => {
            let Some(version) = params["protocolVersion"].as_str() else {
                return Some(error(id, -32602, "Provide a protocol version."));
            };
            let negotiated = match version {
                "2024-11-05" | "2025-03-26" | "2025-06-18" | VERSION => version,
                _ => VERSION,
            };
            json!({
                "protocolVersion":negotiated,
                "capabilities":{"tools":{}},
                "serverInfo":{"name":"devtexttools","version":env!("CARGO_PKG_VERSION")}
            })
        }
        "ping" => json!({}),
        "tools/list" => json!({"tools":[
            {
                "name":"search_tools",
                "description":"Find offline text tools by name, category, or purpose. An empty query lists all tools.",
                "inputSchema":{"type":"object","properties":{"query":{"type":"string"}},"additionalProperties":false},
                "annotations":{"readOnlyHint":true,"openWorldHint":false}
            },
            {
                "name":"run_tool",
                "description":"Run an offline text tool by its registered ID. Use search_tools to find IDs and their parameter hints. Do not send secrets to a client that saves conversations.",
                "inputSchema":{"type":"object","required":["tool"],"properties":{
                    "tool":{"type":"string"},"input":{"type":"string"},"param":{"type":"string"}
                },"additionalProperties":false},
                "annotations":{"readOnlyHint":true,"openWorldHint":false}
            },
            {
                "name":"run_pipeline",
                "description":"Pass text through an ordered list of offline text tools. Each tool receives the previous tool's output.",
                "inputSchema":{"type":"object","required":["steps"],"properties":{
                    "input":{"type":"string"},"steps":{"type":"array","minItems":1,"maxItems":64,"items":{
                        "type":"object","required":["tool"],"properties":{
                            "tool":{"type":"string"},"param":{"type":"string"}
                        },"additionalProperties":false
                    }}
                },"additionalProperties":false},
                "annotations":{"readOnlyHint":true,"openWorldHint":false}
            }
        ]}),
        "tools/call" => {
            let Some(name) = params["name"].as_str() else {
                return Some(error(id, -32602, "Provide a tool name."));
            };
            let empty = json!({});
            let Some(args) = params.get("arguments").unwrap_or(&empty).as_object() else {
                return Some(error(id, -32602, "Tool arguments must be an object."));
            };
            let result = match name {
                "search_tools" => request_text_field(args, "query").map(|query| {
                    let tools = matching_tools(&crate::all_ops(), &query)
                        .filter(|op| available(op))
                        .map(tool_metadata)
                        .collect::<Vec<_>>();
                    json!({"tools":tools}).to_string()
                }),
                "run_tool" => (|| {
                    let id = request_tool_id(args)?;
                    let input = request_text_field(args, "input")?;
                    let param = request_text_field(args, "param")?;
                    run_text_tool(id, &input, &param)
                })(),
                "run_pipeline" => parse_pipeline(args).and_then(|(input, steps)| {
                    crate::ops::run_pipeline(input, &steps, run_text_tool)
                }),
                _ => return Some(error(id, -32602, "Unknown MCP tool.")),
            };
            let (text, is_error) = match result {
                Ok(text) => (text, false),
                Err(message) => (message, true),
            };
            json!({"content":[{"type":"text","text":text}],"isError":is_error})
        }
        _ => return Some(error(id, -32601, "Unknown method.")),
    };
    Some(json!({"jsonrpc":"2.0","id":id,"result":result}))
}

fn available(op: &crate::Op) -> bool {
    op.category != "Files" && !crate::ops::sensitive_tool_id(op.id)
}

fn run_text_tool(id: &str, input: &str, param: &str) -> Result<String, String> {
    let op = crate::find_op(id)
        .filter(available)
        .ok_or_else(|| format!("Tool '{id}' is not available through MCP. Use search_tools."))?;
    let output = (op.run)(input, param)?;
    if output.len() > MAX_REQUEST {
        return Err("Tool output exceeds 4 MiB; split the input or use the command line.".into());
    }
    Ok(output)
}

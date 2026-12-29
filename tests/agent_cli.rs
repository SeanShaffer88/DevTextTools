use serde_json::Value;
use std::io::Write;
use std::process::{Command, Output, Stdio};

fn invoke(args: &[&str], stdin: &str) -> Output {
    let mut child = Command::new(env!("CARGO_BIN_EXE_devtexttools-cli"))
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("start CLI process");
    child
        .stdin
        .take()
        .expect("CLI stdin")
        .write_all(stdin.as_bytes())
        .expect("write CLI input");
    child.wait_with_output().expect("wait for CLI process")
}

#[test]
fn json_catalog_includes_every_registered_operation() {
    let output = invoke(&["--list", "--json"], "");
    assert!(output.status.success());
    let response: Value = serde_json::from_slice(&output.stdout).expect("valid catalog JSON");
    let tools = response["tools"].as_array().expect("tools array");
    assert_eq!(
        response["count"].as_u64(),
        Some(tools.len() as u64),
        "count matches the returned tools"
    );
    assert_eq!(tools.len(), devtexttools::all_ops().len());
    assert!(tools.iter().any(|tool| tool["id"] == "case-upper"));
    assert!(tools.iter().all(|tool| {
        tool["id"].is_string()
            && tool["name"].is_string()
            && tool["category"].is_string()
            && tool["description"].is_string()
    }));
}

#[test]
fn json_request_runs_a_tool_and_returns_one_json_object() {
    let output = invoke(
        &["--request-json"],
        r#"{"tool":"case-upper","input":"hello","param":""}"#,
    );
    assert!(output.status.success());
    let response: Value = serde_json::from_slice(&output.stdout).expect("valid response JSON");
    assert_eq!(response["ok"], true);
    assert_eq!(response["tool"], "case-upper");
    assert_eq!(response["output"], "HELLO");
}

#[test]
fn malformed_json_returns_structured_error_and_nonzero_exit() {
    let output = invoke(&["--request-json"], "{");
    assert_eq!(output.status.code(), Some(2));
    let response: Value = serde_json::from_slice(&output.stdout).expect("valid error JSON");
    assert_eq!(response["ok"], false);
    assert!(response["error"].as_str().is_some());
}

#[test]
fn non_ascii_json_requests_return_valid_structured_responses() {
    let valid = invoke(
        &["--request-json"],
        r#"{"tool":"case-upper","input":"naïve"}"#,
    );
    assert!(valid.status.success());
    let response: Value = serde_json::from_slice(&valid.stdout).expect("valid response JSON");
    assert_eq!(response["output"], "NAÏVE");

    // Ordinary malformed Unicode JSON must produce a valid error response.
    let invalid = invoke(&["--request-json"], r#"{"é":"雪","#);
    assert_eq!(invalid.status.code(), Some(2));
    let response: Value = serde_json::from_slice(&invalid.stdout).expect("valid error JSON");
    assert_eq!(response["ok"], false);
    assert!(response["error"].as_str().is_some());
}

#[test]
fn mcp_rejects_overdeep_json_and_continues_with_next_request() {
    // A small, ordinary nested value beyond the parser's default depth limit.
    // This is a bounded protocol check, not a vulnerability reproducer.
    let deep = format!("{}0{}", "[".repeat(140), "]".repeat(140));
    let input = format!(
        "{deep}\n{}\n",
        r#"{"jsonrpc":"2.0","id":"synthetic-雪","method":"ping"}"#
    );
    let output = invoke(&["--mcp"], &input);
    assert!(output.status.success());
    assert!(output.stderr.is_empty());
    let stdout = String::from_utf8(output.stdout).expect("UTF-8 protocol response");
    let messages: Vec<Value> = stdout
        .lines()
        .map(|line| serde_json::from_str(line).expect("JSON-RPC"))
        .collect();
    assert_eq!(messages.len(), 2);
    assert_eq!(messages[0]["id"], Value::Null);
    assert_eq!(messages[0]["error"]["code"], -32700);
    assert_eq!(messages[1]["id"], "synthetic-雪");
    assert_eq!(messages[1]["result"], serde_json::json!({}));
}

#[test]
fn unknown_tool_returns_structured_error_and_nonzero_exit() {
    let output = invoke(
        &["--request-json"],
        r#"{"tool":"not-a-real-tool","input":"hello"}"#,
    );
    assert_eq!(output.status.code(), Some(1));
    let response: Value = serde_json::from_slice(&output.stdout).expect("valid error JSON");
    assert_eq!(response["ok"], false);
    assert_eq!(response["tool"], "not-a-real-tool");
    assert!(response["error"].as_str().is_some());
}

#[test]
fn pipeline_chains_tools_and_reports_the_failing_step() {
    let output = invoke(
        &["pipeline", "--json"],
        r#"{"input":"hello","steps":[{"tool":"case-upper"},{"tool":"case-lower"}]}"#,
    );
    assert!(output.status.success());
    let value: Value = serde_json::from_slice(&output.stdout).expect("pipeline JSON");
    assert_eq!(value["output"], "hello");

    let output = invoke(
        &["pipeline", "--json"],
        r#"{"steps":[{"tool":"case-upper"},{"tool":"not-a-tool"}]}"#,
    );
    assert_eq!(output.status.code(), Some(1));
    let value: Value = serde_json::from_slice(&output.stdout).expect("pipeline error JSON");
    assert!(value["error"].as_str().expect("error").contains("Step 2"));
    let output = invoke(&["pipeline", "--json"], r#"{"steps":[]}"#);
    assert_eq!(output.status.code(), Some(2));
}

#[test]
fn mcp_negotiates_discovers_and_runs_tools_without_exposing_file_access() {
    use serde_json::json;
    let requests = [
        json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"test","version":"1"}}}),
        json!({"jsonrpc":"2.0","method":"notifications/initialized"}),
        json!({"jsonrpc":"2.0","id":2,"method":"tools/list"}),
        json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"search_tools","arguments":{"query":"case-upper"}}}),
        json!({"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"run_tool","arguments":{"tool":"case-upper","input":"hello\n"}}}),
        json!({"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"run_pipeline","arguments":{"input":"hello","steps":[{"tool":"case-upper"},{"tool":"case-lower"}]}}}),
        json!({"jsonrpc":"2.0","id":6,"method":"tools/call","params":{"name":"run_tool","arguments":{"tool":"file-info","input":"not-read.txt"}}}),
        json!({"jsonrpc":"2.0","id":7,"method":"tools/call","params":{"name":"run_pipeline","arguments":{"steps":[{"tool":"gen-password"}]}}}),
        json!({"jsonrpc":"2.0","id":"eight","method":"ping"}),
    ];
    let mut input: String = requests
        .iter()
        .map(|request| format!("{request}\n"))
        .collect();
    input.push_str("{\n");
    let output = invoke(&["--mcp"], &input);
    assert!(output.status.success());
    assert!(output.stderr.is_empty());
    let stdout = String::from_utf8(output.stdout).expect("UTF-8 protocol response");
    let messages: Vec<Value> = stdout
        .lines()
        .map(|line| serde_json::from_str(line).expect("JSON-RPC"))
        .collect();
    assert_eq!(messages.len(), 9);
    assert_eq!(messages[0]["result"]["protocolVersion"], "2025-06-18");
    assert_eq!(
        messages[1]["result"]["tools"]
            .as_array()
            .expect("tools")
            .len(),
        3
    );
    let content = |i: usize| &messages[i]["result"]["content"][0]["text"];
    let catalog: Value =
        serde_json::from_str(content(2).as_str().expect("catalog text")).expect("catalog JSON");
    assert!(catalog["tools"]
        .as_array()
        .expect("tool list")
        .iter()
        .any(|t| t["id"] == "case-upper"));
    assert_eq!(content(3), "HELLO\n");
    assert_eq!(content(4), "hello");
    assert_eq!(messages[5]["result"]["isError"], true);
    assert_eq!(messages[6]["result"]["isError"], true);
    assert_eq!(messages[7]["id"], "eight");
    assert_eq!(messages[8]["error"]["code"], -32700);
}

#[test]
fn replace_preview_reports_matches_but_changes_nothing() {
    let root = std::env::temp_dir().join(format!(
        "devtexttools-preview-{}-{}",
        std::process::id(),
        rand::random::<u64>()
    ));
    std::fs::create_dir(&root).expect("create scratch folder");
    let source = root.join("notes.TXT");
    std::fs::write(&source, "line 1\nlog1 log2\n").expect("write source");
    let excluded = root.join("excluded.md");
    std::fs::write(&excluded, "log3").expect("write excluded source");
    let hidden = root.join(".git");
    std::fs::create_dir(&hidden).expect("create ignored directory");
    let hidden_text = hidden.join("ignored.txt");
    std::fs::write(&hidden_text, "log4").expect("write ignored source");
    let output = invoke(
        &[
            "replace-preview",
            root.to_str().expect("scratch path"),
            "--json",
        ],
        r#"{"find":"log[0-9]","regex":true,"extensions":"txt"}"#,
    );
    let contents = std::fs::read_to_string(&source).expect("source still exists");
    let made_backup = root.join("notes.TXT.bak").exists();
    for file in [&source, &excluded, &hidden_text] {
        std::fs::remove_file(file).expect("remove test file");
    }
    std::fs::remove_dir(&hidden).expect("remove test .git folder");
    std::fs::remove_dir(&root).expect("remove scratch folder");
    assert!(output.status.success());
    assert!(!made_backup);
    assert_eq!(contents, "line 1\nlog1 log2\n");
    let result: Value = serde_json::from_slice(&output.stdout).expect("preview JSON");
    let files = result["files"].as_array().expect("matching files");
    assert_eq!(files.len(), 1);
    assert_eq!(files[0]["matches"], 2);
    assert_eq!(files[0]["samples"][0]["line"], 2);
    assert_eq!(files[0]["samples"][0]["text"], "log1 log2");
    assert_eq!(result["truncated"], false);
}

#[test]
fn replace_copy_uses_the_regex_captures_without_overwriting_a_path() {
    let root = std::env::temp_dir().join(format!(
        "devtexttools-copy-{}-{}",
        std::process::id(),
        rand::random::<u64>()
    ));
    std::fs::create_dir(&root).expect("create test folder");
    let source = root.join("source.txt");
    let dest = root.join("result.txt");
    let bounded = root.join("too-large.txt");
    std::fs::write(&source, "first id42\nid23\n").expect("write fixture");
    let apply = |dest: &std::path::Path, request: &str| {
        invoke(
            &[
                "replace-copy",
                source.to_str().expect("source path"),
                dest.to_str().expect("output path"),
                "--json",
            ],
            request,
        )
    };
    let out = apply(
        &dest,
        r#"{"find":"id([0-9]+)","replace":"row$1","regex":true}"#,
    );
    assert!(out.status.success(), "{:?}", out.stdout);
    let result: Value = serde_json::from_slice(&out.stdout).expect("replace result JSON");
    assert_eq!(result["replacements"], 2);
    assert_eq!(
        std::fs::read_to_string(&source).expect("undisturbed source"),
        "first id42\nid23\n"
    );
    assert_eq!(
        std::fs::read_to_string(&dest).expect("result"),
        "first row42\nrow23\n"
    );
    let out = apply(&dest, r#"{"find":"id","replace":"other"}"#);
    assert_eq!(out.status.code(), Some(1));
    assert_eq!(
        std::fs::read_to_string(&dest).expect("undisturbed result"),
        "first row42\nrow23\n"
    );
    std::fs::write(&source, "x".repeat(120_000)).expect("write expanding fixture");
    let request = serde_json::json!({"find":"x", "replace":"y".repeat(100)}).to_string();
    let out = apply(&bounded, &request);
    assert_eq!(out.status.code(), Some(1));
    assert!(!bounded.exists());
    assert_eq!(std::fs::read_dir(&root).expect("test folder").count(), 2);
    std::fs::remove_file(source).expect("remove fixture");
    std::fs::remove_file(dest).expect("remove output");
    std::fs::remove_dir(root).expect("remove test folder");
}

#[test]
fn file_mode_reads_input_from_a_file_and_writes_output_to_a_file() {
    let dir = std::env::temp_dir().join(format!("dtt-cli-file-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let input_path = dir.join("input.txt");
    let output_path = dir.join("output.txt");
    std::fs::write(&input_path, "hello file mode\n").unwrap();

    let output = invoke(
        &[
            "case-upper",
            "--in",
            input_path.to_str().unwrap(),
            "--out",
            output_path.to_str().unwrap(),
        ],
        "",
    );
    assert!(output.status.success());
    let saved = std::fs::read_to_string(&output_path).unwrap();
    assert_eq!(saved, "HELLO FILE MODE");

    // A missing input file is a clean error, not a panic.
    let missing = dir.join("nope.txt");
    let output = invoke(&["case-upper", "--in", missing.to_str().unwrap()], "");
    assert!(!output.status.success());

    std::fs::remove_dir_all(&dir).ok();
}

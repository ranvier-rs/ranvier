//! `ranvier ops mcp`.

use super::*;
use std::io::{BufRead, BufReader, Lines};
use std::process::{Child, ChildStdin, ChildStdout};

/// A client that writes the protocol by hand.
struct Tool {
    program: Child,
    says: ChildStdin,
    hears: Lines<BufReader<ChildStdout>>,
    last: u32,
}

impl Tool {
    fn new(service: &Service, token: &str) -> Self {
        let mut command = service.program(token);
        let command = command
            .arg("mcp")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped());
        let mut program = command.spawn().unwrap();
        let says = program.stdin.take().unwrap();
        let hears = BufReader::new(program.stdout.take().unwrap()).lines();
        Self {
            program,
            says,
            hears,
            last: 0,
        }
    }

    fn tell(&mut self, message: &Value) {
        writeln!(self.says, "{message}").unwrap();
    }

    fn ask(&mut self, method: &str, params: &Value) -> Value {
        self.last += 1;
        self.tell(&json!({"jsonrpc": "2.0", "id": self.last, "method": method, "params": params}));
        let answer = self.hears.next().unwrap().unwrap();
        let answer: Value = serde_json::from_str(&answer).unwrap();
        assert_eq!(answer["id"], self.last, "{answer}");
        answer
    }

    /// As clients did until the version of 2026-07-28.
    fn greet(&mut self) -> Value {
        let me = json!({"protocolVersion": "2025-06-18", "capabilities": {},
            "clientInfo": {"name": "test", "version": "1"}});
        let answer = self.ask("initialize", &me);
        self.tell(&json!({"jsonrpc": "2.0", "method": "notifications/initialized"}));
        answer["result"].clone()
    }

    fn call(&mut self, name: &str, arguments: &Value) -> Value {
        let call = json!({"name": name, "arguments": arguments});
        self.ask("tools/call", &call)["result"].clone()
    }

    fn end(mut self) -> i32 {
        drop(self.says);
        self.program.wait().unwrap().code().unwrap()
    }
}

fn names(tools: &Value) -> Vec<&str> {
    let tools = tools["result"]["tools"].as_array().unwrap();
    tools
        .iter()
        .map(|tool| tool["name"].as_str().unwrap())
        .collect()
}

const LOOKS: [&str; 7] = [
    "list_executions",
    "explain_execution",
    "execution_history",
    "execution_definition",
    "list_schedules",
    "list_runners",
    "store_state",
];

#[tokio::test(flavor = "multi_thread")]
async fn cli_008_a_tool_looks_and_proposes() {
    let service = Service::new(&["r-1"]).await;
    let mut tool = Tool::new(&service, BOT);
    let hello = tool.greet();
    assert_eq!(hello["serverInfo"]["name"], "ranvier");
    assert!(
        hello["instructions"]
            .as_str()
            .unwrap()
            .contains("Do not guess")
    );

    let tools = tool.ask("tools/list", &json!({}));
    let mut all = LOOKS.to_vec();
    all.extend(["propose_action", "take_back_proposal"]);
    assert_eq!(names(&tools), all);
    for one in tools["result"]["tools"].as_array().unwrap() {
        let looks = LOOKS.contains(&one["name"].as_str().unwrap());
        assert_eq!(one["annotations"]["readOnlyHint"], looks, "{one}");
        assert_eq!(one["inputSchema"]["type"], "object", "{one}");
    }

    let found = tool.call("list_executions", &json!({"state": "held", "limit": 5}));
    assert_eq!(
        found["structuredContent"]["items"][0]["id"], "r-1",
        "{found}"
    );
    for (name, arguments) in [
        ("execution_history", json!({"id": "r-1"})),
        ("execution_definition", json!({"id": "r-1"})),
        ("list_schedules", json!({})),
        ("list_runners", json!({})),
        ("store_state", json!({})),
    ] {
        let said = tool.call(name, &arguments);
        assert!(said["structuredContent"].is_object(), "{name}: {said}");
        assert_ne!(said["isError"], true, "{name}: {said}");
    }
    let shown = tool.call("explain_execution", &json!({"id": "r-1"}));
    let revision = &shown["structuredContent"]["execution"]["revision"];

    // Also what it could do by itself if it were a person.
    let action = json!({"kind": "did_not_happen", "step": "pay"});
    let propose = json!({"id": "r-1", "revision": revision, "action": action, "reason": "asked"});
    let proposed = tool.call("propose_action", &propose);
    assert_eq!(
        proposed["structuredContent"]["outcome"], "proposed",
        "{proposed}"
    );
    let stale = tool.call("propose_action", &propose);
    assert_eq!(stale["isError"], true);
    let why = stale["content"][0]["text"].as_str().unwrap();
    assert!(why.contains("revision is now"), "{why}");
    let revision = &proposed["structuredContent"]["revision"];
    let back = json!({"id": "r-1", "revision": revision, "reason": "I was wrong"});
    let back = tool.call("take_back_proposal", &back);
    assert_ne!(back["isError"], true, "{back}");
    let held = service.client.explain("r-1").await.unwrap();
    assert!(held.proposal.is_none() && held.summary.step.as_deref() == Some("pay"));
    assert_eq!(tool.end(), 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn cli_008_not_with_the_token_of_a_person() {
    let service = Service::new(&["r-1"]).await;
    let kim = service.ops(KIM, "mcp");
    assert!(
        kim.code == 2 && kim.err.contains("kim is a person"),
        "{kim:?}"
    );
    // One that decides nothing is not offered it.
    let mut eye = Tool::new(&service, EYE);
    eye.greet();
    assert_eq!(names(&eye.ask("tools/list", &json!({}))), LOOKS);
    let act = eye.ask(
        "tools/call",
        &json!({"name": "propose_action", "arguments": {}}),
    );
    assert_eq!(act["error"]["code"], -32602, "{act}");
    assert_eq!(eye.end(), 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn cli_009_what_a_tool_gets_wrong() {
    let service = Service::new(&[]).await;
    let mut tool = Tool::new(&service, BOT);
    // Since 2026-07-28 there is no greeting: every request says what it needs to.
    let meta = json!({"_meta": {
        "io.modelcontextprotocol/protocolVersion": "2026-07-28",
        "io.modelcontextprotocol/clientInfo": {"name": "test", "version": "1"},
        "io.modelcontextprotocol/clientCapabilities": {}}});
    let found = tool.ask("server/discover", &meta);
    let versions = &found["result"]["supportedVersions"];
    assert!(
        versions.as_array().unwrap().contains(&json!("2026-07-28")),
        "{found}"
    );
    for (name, arguments, why) in [
        ("explain_execution", json!({}), "missing field `id`"),
        ("explain_execution", json!({"id": "r-9"}), "there is none"),
        (
            "list_executions",
            json!({"status": "held"}),
            "unknown field `status`",
        ),
        ("store_state", json!({"mode": "stopped"}), "unknown field"),
        (
            "propose_action",
            json!({"id": "r-1", "revision": 1, "reason": "x",
            "action": {"kind": "approve"}}),
            "unknown variant `approve`",
        ),
    ] {
        let mut call = meta.clone();
        call["name"] = name.into();
        call["arguments"] = arguments;
        let said = tool.ask("tools/call", &call)["result"].clone();
        assert_eq!(said["isError"], true, "{name}: {said}");
        let text = said["content"][0]["text"].as_str().unwrap();
        assert!(text.contains(why), "{name}: {text}");
    }
    assert_eq!(tool.end(), 0);
}

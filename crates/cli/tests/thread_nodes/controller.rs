use std::collections::VecDeque;
use std::process::Stdio;

use hanafubuki_agent_app_server_protocol::error::PROTOCOL_VERSION;
use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, Lines};
use tokio::process::{Child, ChildStdout, Command};

use super::support::Home;

/// The original interactive controller. Notifications and acknowledgements
/// share stdout even when the peer is driving a background turn.
pub(super) struct Controller {
    child: Child,
    reader: Lines<BufReader<ChildStdout>>,
    events: VecDeque<Value>,
}

impl Controller {
    pub async fn start(home: &Home) -> Self {
        let mut child = Command::from(home.command())
            .arg("--data-dir")
            .arg(home.home.join("data"))
            .args(["--thread-node", "main", "app-server"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .unwrap();
        let reader = BufReader::new(child.stdout.take().unwrap()).lines();
        let mut this = Self {
            child,
            reader,
            events: VecDeque::new(),
        };
        this.call(
            "initialize",
            json!({
                "protocolVersion":PROTOCOL_VERSION,
                "clientInfo":{"name":"thread-test"},"capabilities":{"approvalRequests":true}
            }),
        )
        .await;
        this
    }

    pub async fn kill(mut self) {
        self.child.kill().await.unwrap();
    }

    pub async fn stop(mut self) {
        drop(self.child.stdin.take());
        assert!(self.child.wait().await.unwrap().success());
    }

    async fn write(&mut self, frame: Value) {
        let mut line = serde_json::to_vec(&frame).unwrap();
        line.push(b'\n');
        self.child
            .stdin
            .as_mut()
            .unwrap()
            .write_all(&line)
            .await
            .unwrap();
    }

    async fn next(&mut self) -> Value {
        let line = self
            .reader
            .next_line()
            .await
            .unwrap()
            .expect("server exited");
        serde_json::from_str(&line).unwrap()
    }

    pub async fn call(&mut self, method: &str, params: Value) -> Value {
        self.write(json!({"jsonrpc":"2.0","id":1,"method":method,"params":params}))
            .await;
        loop {
            let mut frame = self.next().await;
            if frame.get("method").is_some() {
                self.events.push_back(frame);
            } else {
                assert_eq!(frame["id"], 1);
                assert!(frame.get("error").is_none(), "{method}: {}", frame["error"]);
                return frame["result"].take();
            }
        }
    }

    pub async fn create(&mut self) {
        let session = self
            .call(
                "session/create",
                json!({"mode":"default","model":"fixture-model"}),
            )
            .await;
        assert_eq!(session["sessionId"], 1);
    }

    pub async fn prompt(&mut self, text: &str) {
        self.call(
            "session/prompt",
            json!({"sessionId":1,"contentBlocks":[{"type":"text","text":text}]}),
        )
        .await;
    }

    pub async fn completed(&mut self, mut expect_approval: bool) -> Vec<Value> {
        let mut updates = Vec::new();
        loop {
            let frame = match self.events.pop_front() {
                Some(value) => value,
                None => self.next().await,
            };
            let p = &frame["params"];
            if frame["method"] == "approval/request" {
                assert!(expect_approval);
                assert_eq!(p["action"]["kind"], "thread_operation");
                expect_approval = false;
                self.write(json!({"jsonrpc":"2.0","method":"approval/answer","params":{
                    "sessionId":p["sessionId"], "turnId":p["turnId"],"generation":p["generation"],
                    "requestId":p["requestId"],"decision":"allow_once"
                }}))
                .await;
            }
            let event = &p["event"];
            if let Some(batch) = event["kind"]["backgroundUpdates"].as_array() {
                updates.extend_from_slice(batch);
            }
            match event["kind"]["type"].as_str() {
                Some("turn_failed" | "turn_cancelled") => panic!("turn failed: {event}"),
                Some("turn_completed") => {
                    assert!(!expect_approval);
                    return updates;
                }
                _ => {}
            }
        }
    }
}

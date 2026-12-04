//! A minimal agent loop behind a gate (examples/gate.rs), in dev mode.
//!
//! `driver::gate` turns an ask into a directive to `agent`; `agent` runs a
//! builtin directive-mode turn that calls one executable tool and then
//! answers; the result comes back to the gate, which answers the asker.
//! The LLM speaks the OpenAI protocol, as the live `6-Luna` profile does.

mod support;

use std::path::Path;
use std::process::Stdio;
use std::time::Duration;

use gllmh::paths::{service_config, service_socket};
use gllmh::protocol::local::{self, StatusInput, StatusOutput};
use gllmh::protocol::tool::{ENV_SERVICE_CONFIG, ENV_SERVICE_SOCKET};
use gllmh::types::{InteractionKind, InteractionState, Outcome, Sender};
use serde_json::{Value, json};
use support::dev::{Dev, eventually_async, wait_connectable, write_config, write_script};
use support::examples::example;
use support::fake_llm::{FakeLlm, Matcher, Reply, Rule, ToolCall};
use tokio::process::Command;
use ulid::Ulid;

const T: Duration = Duration::from_secs(30);

fn rule(contains: &str, response: Reply) -> Rule {
    Rule {
        matcher: Matcher { model_id: Some("gpt-6-luna".into()), contains: Some(contains.into()) },
        repeat: true,
        delay_ms: 0,
        response,
    }
}

fn config(dev: &Dev, base_url: &str, ask_socket: &Path) {
    let clock = write_script(dev.dir.path(), "clock", "#!/bin/sh\necho 12:00\n");
    let schema = dev.dir.path().join("clock.json");
    std::fs::write(
        &schema,
        json!({ "name": "clock", "description": "The current time", "input": { "type": "object", "properties": {} } })
            .to_string(),
    )
    .unwrap();
    write_config(
        &dev.config,
        &[
            (
                "runtime",
                "loop",
                json!({
                    "name": "loop", "users": ["driver", "agent"],
                    "allow_messages": {},
                    "allow_directives": { "driver::gate": ["agent"] },
                    "restart": "never"
                }),
            ),
            (
                "user",
                "driver",
                json!({
                    "name": "driver", "system_user": "driver",
                    "services": { "gate": {
                        "command": example("gate"), "args": [], "restart": "on_failure", "required": true,
                        "config": { "to": "agent", "ask_socket": ask_socket }
                    } }
                }),
            ),
            (
                "user",
                "agent",
                json!({
                    "name": "agent", "system_user": "agent",
                    "composer_profile": "worker", "llm_profiles": ["6-Luna"], "tool_profiles": ["clock"]
                }),
            ),
            (
                "composer",
                "worker",
                json!({
                    "name": "worker", "engine": "builtin", "work_mode": "act",
                    "max_steps_per_turn": 5, "builtin": { "mode": "directive" }
                }),
            ),
            (
                "llm",
                "6-Luna",
                json!({
                    "name": "6-Luna", "protocol": "openai", "model_id": "gpt-6-luna", "base_url": base_url,
                    "thinking": { "native": "optional", "on": false, "returned": "none", "replay": "never" },
                    "context_window": 100000, "max_output": 1024, "tuning": [], "timeout_s": 10, "max_retries": 0
                }),
            ),
            (
                "tool",
                "clock",
                json!({ "name": "clock", "tool_bin": clock, "tool_schema": schema, "timeout_s": 5, "hazardness": "safe" }),
            ),
        ],
    );
}

#[tokio::test]
async fn an_ask_runs_one_agent_loop_and_comes_back_through_the_gate() {
    let fake = FakeLlm::start(vec![
        // Step 1: the directive's task block → ask for the tool.
        rule(
            "what time is it",
            Reply::Message {
                text: None,
                thinking: None,
                tool_calls: vec![ToolCall { name: "clock".into(), arguments: json!({}) }],
            },
        ),
        // Step 2: the tool result → answer, which ends the turn.
        rule("12:00", Reply::Message { text: Some("It is 12:00.".into()), thinking: None, tool_calls: vec![] }),
    ])
    .await
    .unwrap();

    let mut dev = Dev::new("/nonexistent", "loop");
    dev.config = dev.dir.path().join("config");
    let ask_socket = dev.dir.path().join("ask.sock");
    config(&dev, fake.base_url(), &ask_socket);

    dev.start_broker("driver").await;
    dev.start_valet("driver").await;
    dev.start_valet("agent").await;

    // In dev mode nothing starts services; run the gate as its unit would.
    let data = dev.data_dir("driver");
    let _gate = Command::new(example("gate"))
        .env(ENV_SERVICE_SOCKET, service_socket(&data, "gate"))
        .env(ENV_SERVICE_CONFIG, service_config(&data, "gate"))
        .stdin(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    wait_connectable(&ask_socket).await;

    // The asker's side: the gate's own client mode.
    let asked = tokio::time::timeout(
        T,
        Command::new(example("gate")).arg("ask").arg(&ask_socket).arg("what time is it?").output(),
    )
    .await
    .expect("ask timed out")
    .unwrap();
    assert!(asked.status.success(), "ask failed: {}", String::from_utf8_lossy(&asked.stdout));
    let answer: Value = serde_json::from_slice(&asked.stdout).unwrap();
    assert_eq!(answer["outcome"], "done");
    assert_eq!(answer["text"], "It is 12:00.");

    // Two model calls, the second carrying the tool's output.
    let requests = fake.requests();
    assert_eq!(requests.len(), 2);
    assert!(requests[1].body.to_string().contains("12:00"));

    // The run: the gate's directive and the agent's result, both closed.
    let root: Ulid = answer["id"].as_str().unwrap().parse().unwrap();
    let rows = eventually_async(T, || async {
        let (ui, _incoming) = dev.client("driver").await;
        let out: StatusOutput = ui.request(local::STATUS, &StatusInput { root }).await.ok()?;
        out.interactions.iter().all(|row| row.state == InteractionState::Closed).then_some(out.interactions)
    })
    .await;
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].kind, InteractionKind::Directive);
    assert_eq!(rows[0].from, Sender::service("driver", "gate"));
    assert_eq!(rows[0].outcome, Some(Outcome::Done));
    assert_eq!(rows[1].kind, InteractionKind::Result);
    assert_eq!(rows[1].to, "driver");
    assert_eq!(rows[1].outcome, Some(Outcome::Received));
}

//! A gate: turns asks on its own socket into directives, and answers each
//! with the directive's result (sections 6.3 and 7).
//!
//! As a service (no arguments) it reads `{to, ask_socket}` from its config,
//! connects to `GLLMH_SERVICE_SOCKET`, and serves `ask_socket` with one JSON
//! object per line:
//!
//! ```text
//! -> {"task": "…", "context"?: [{"name": "…", "content": "…"}]}
//! <- {"id": "<directive>", "outcome": "done", "text": "…"}   or   {"error": {code, message, retry}}
//! ```
//!
//! `gate ask <ask_socket> <task>` is the matching client: one ask, one line out.
//!
//! Results arrive at least once, so they are deduplicated by interaction id,
//! and each notify is acknowledged only after its result was handed to the
//! asker (or printed to stdout when nobody is waiting for it).
#[allow(dead_code)]
mod common;

use std::collections::{BTreeMap, HashMap, HashSet};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use anyhow::{Context, Result, bail};
use gllmh::frame::{CallError, ErrorBody, Peer, codes};
use gllmh::protocol::local::{NOTIFY, NotifyInput, SUBMIT, SubmitInput, SubmitOutput};
use gllmh::types::{Block, Interaction, InteractionId, InteractionKind};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::{UnixListener, UnixStream};
use tokio::sync::{oneshot, watch};

use common::{Backoff, connect, line, load_config, stdout_line};

#[derive(Deserialize)]
struct Config {
    /// The agent that receives each directive.
    to: String,
    /// Where askers connect.
    ask_socket: PathBuf,
}

#[derive(Deserialize)]
struct Ask {
    task: String,
    #[serde(default)]
    context: Vec<Block>,
}

#[derive(Serialize)]
struct Answer {
    id: InteractionId,
    outcome: Value,
    text: Value,
}

#[derive(Default)]
struct Pending {
    waiting: HashMap<InteractionId, oneshot::Sender<Interaction>>,
    /// Results whose submit reply had not been handled yet.
    early: HashMap<InteractionId, Interaction>,
    seen: HashSet<InteractionId>,
}

struct Gate {
    to: String,
    valet: watch::Receiver<Option<Peer>>,
    pending: Mutex<Pending>,
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.as_slice() {
        [] => serve().await,
        [ask, socket, task @ ..] if ask == "ask" && !task.is_empty() => {
            client(Path::new(socket), &task.join(" ")).await
        }
        _ => bail!("usage: gate            (as a service)\n       gate ask <ask_socket> <task>"),
    }
}

async fn client(socket: &Path, task: &str) -> Result<()> {
    let stream = UnixStream::connect(socket).await.with_context(|| format!("connect to {}", socket.display()))?;
    let (read, mut write) = stream.into_split();
    write.write_all(&line(&json!({ "task": task }))?).await?;
    let answer = BufReader::new(read).lines().next_line().await?.context("gate closed without an answer")?;
    stdout_line(format!("{answer}\n").as_bytes())?;
    let answer: Value = serde_json::from_str(&answer)?;
    if answer["outcome"] != "done" {
        std::process::exit(1);
    }
    Ok(())
}

async fn serve() -> Result<()> {
    let (socket, config) = load_config::<Config>()?;
    let (valet_tx, valet) = watch::channel(None);
    let gate = Arc::new(Gate { to: config.to, valet, pending: Mutex::default() });
    tokio::spawn(valet_loop(gate.clone(), socket, valet_tx));

    match std::fs::remove_file(&config.ask_socket) {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
            return Err(error).with_context(|| format!("remove {}", config.ask_socket.display()));
        }
        _ => {}
    }
    let listener =
        UnixListener::bind(&config.ask_socket).with_context(|| format!("bind {}", config.ask_socket.display()))?;
    std::fs::set_permissions(&config.ask_socket, std::fs::Permissions::from_mode(0o600))?;
    tracing::info!(socket = %config.ask_socket.display(), "gate ready");
    loop {
        let (stream, _) = listener.accept().await?;
        let gate = gate.clone();
        tokio::spawn(async move {
            if let Err(error) = asker(gate, stream).await {
                tracing::warn!(%error, "asker connection ended");
            }
        });
    }
}

/// One asker connection: one answer line per ask line, in order.
async fn asker(gate: Arc<Gate>, stream: UnixStream) -> Result<()> {
    let (read, mut write) = stream.into_split();
    let mut lines = BufReader::new(read).lines();
    while let Some(text) = lines.next_line().await? {
        let reply = match serde_json::from_str::<Ask>(&text) {
            Ok(ask) => match gate.ask(ask).await {
                Ok(answer) => serde_json::to_value(answer)?,
                Err(error) => json!({ "error": error }),
            },
            Err(error) => json!({ "error": ErrorBody::new(codes::BAD_FRAME, error.to_string()) }),
        };
        write.write_all(&line(&reply)?).await?;
    }
    Ok(())
}

impl Gate {
    async fn ask(&self, ask: Ask) -> Result<Answer, ErrorBody> {
        let mut context = vec![Block { name: "task".into(), content: ask.task }];
        context.extend(ask.context);
        let input = SubmitInput {
            kind: InteractionKind::Directive,
            to: self.to.clone(),
            body: None,
            context: Some(context),
            caused_by: None,
        };

        let peer = self.valet.clone().wait_for(Option::is_some).await.map_err(unavailable)?.clone().unwrap();
        let submitted: SubmitOutput = match peer.request(SUBMIT, &input).await {
            Ok(output) => output,
            Err(CallError::Remote(error)) => return Err(error),
            // The directive may or may not exist; its result, if any, is printed when it arrives.
            Err(error) => return Err(ErrorBody::new("acceptance_unknown", error.to_string())),
        };

        let (tx, rx) = oneshot::channel();
        {
            let mut pending = self.pending.lock().unwrap();
            match pending.early.remove(&submitted.id) {
                Some(result) => return Ok(answer(submitted.id, result)),
                None => pending.waiting.insert(submitted.id, tx),
            };
        }
        let result = rx.await.map_err(unavailable)?;
        Ok(answer(submitted.id, result))
    }

    /// Hand a result to whoever asked for it. Returns once it is safe to ack.
    fn deliver(&self, result: Interaction) -> Result<()> {
        let Some(directive) = result.caused_by else { return Ok(()) };
        let mut pending = self.pending.lock().unwrap();
        if !pending.seen.insert(result.id) {
            return Ok(());
        }
        let result = match pending.waiting.remove(&directive) {
            Some(tx) => match tx.send(result) {
                Ok(()) => return Ok(()),
                Err(result) => result,
            },
            None => {
                // Either its submit reply is still in flight, or nobody asked in
                // this process's lifetime. Keep it for the first case, print it
                // for the second.
                pending.early.insert(directive, result.clone());
                result
            }
        };
        stdout_line(&line(&result)?)?;
        Ok(())
    }
}

fn answer(id: InteractionId, result: Interaction) -> Answer {
    Answer {
        id,
        outcome: serde_json::to_value(result.turn_outcome).unwrap_or(Value::Null),
        text: result.body.unwrap_or(Value::Null),
    }
}

fn unavailable(error: impl std::fmt::Display) -> ErrorBody {
    ErrorBody::retryable("gate_unavailable", error.to_string())
}

/// Hold the valet connection, reconnecting with backoff, and take notifies.
async fn valet_loop(gate: Arc<Gate>, socket: PathBuf, valet: watch::Sender<Option<Peer>>) -> Result<()> {
    let mut backoff = Backoff::default();
    loop {
        let (peer, mut incoming) = connect(&socket, &mut backoff).await?;
        valet.send_replace(Some(peer));
        backoff = Backoff::default();
        while let Some(request) = incoming.next().await {
            if request.op != NOTIFY {
                request.responder.err(ErrorBody::new(codes::UNKNOWN_OP, request.op));
                continue;
            }
            let Some((notice, responder)) = request.parse::<NotifyInput>() else { continue };
            if notice.interaction.kind == InteractionKind::Result
                && let Err(error) = gate.deliver(notice.interaction)
            {
                // Leave it unacknowledged; the valet forwards it again.
                tracing::error!(%error, "could not hand off a result");
                continue;
            }
            responder.ok(BTreeMap::<String, Value>::new());
        }
        valet.send_replace(None);
        tracing::warn!("valet connection closed; reconnecting");
        backoff.wait().await;
    }
}

//! `ohdoo mcp`, which an AI agent starts to use the app. It speaks the Model Context
//! Protocol on its standard input and output, and passes each question to the app that
//! is open. It says what tools there are by itself, so that an agent that starts
//! before the app finds them. It opens no window and reads nothing.

use std::{
    io::{self, BufRead, BufReader, Write},
    os::unix::net::UnixStream,
    path::PathBuf,
    process::ExitCode,
    time::Duration,
};

use client_core::{
    agents,
    mcp::{About, Reply, Server},
};
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// As in `tauri.conf.json`, which this part of the program does not read.
#[cfg_attr(feature = "selftest", allow(dead_code))]
const IDENTIFIER: &str = "io.github.lozavajuandev.ohdoo";
/// More than the app gives to Odoo, twice.
const PATIENCE: Duration = Duration::from_secs(90);
const CLOSED: &str = "Ohdoo is not open, or the person shares no account with agents. Ask them to open it and, \
with the button with two people, to edit an account and turn on 'AI agents can read it' ('Los agentes de IA \
pueden leerla').";

#[derive(Serialize, Deserialize)]
pub struct Question {
    pub client: String,
    pub tool: String,
    pub arguments: Value,
}

/// Where the app listens. A path of a socket has about a hundred letters at most.
#[cfg(not(feature = "selftest"))]
pub fn socket() -> Option<PathBuf> {
    let folder = dirs::config_dir()?.join(IDENTIFIER);
    Some(folder.join("agents").join("socket"))
}

/// Says which self-test started this program.
#[cfg(feature = "selftest")]
pub const SELFTEST: &str = "OHDOO_SELFTEST";

/// The self-test never meets the app of whoever runs it.
#[cfg(feature = "selftest")]
pub fn socket() -> Option<PathBuf> {
    let me = || std::process::id().to_string();
    let run = std::env::var(SELFTEST).unwrap_or_else(|_| me());
    Some(
        std::env::temp_dir()
            .join(format!("ohdoo-{run}"))
            .join("socket"),
    )
}

pub fn run() -> ExitCode {
    let mut server = Server::new(About {
        version: env!("CARGO_PKG_VERSION"),
        instructions: agents::INSTRUCTIONS,
        tools: agents::tools(),
    });
    // It leaves when the agent has no more to say and has every answer.
    std::thread::scope(|scope| {
        for line in io::stdin().lock().lines() {
            let Ok(line) = line else { break };
            match server.receive(&line) {
                Reply::Nothing => {}
                Reply::Say(message) => say(&message),
                Reply::Call(call) => {
                    scope.spawn(move || {
                        let question = Question {
                            client: call.client.clone(),
                            tool: call.tool.clone(),
                            arguments: call.arguments.clone(),
                        };
                        let outcome = ask(&question).unwrap_or_else(|_| Err(CLOSED.into()));
                        say(&call.answer(outcome));
                    });
                }
            }
        }
    });
    ExitCode::SUCCESS
}

/// Whole lines, whoever else is answering.
fn say(message: &Value) {
    let mut out = io::stdout().lock();
    let _ = writeln!(out, "{message}").and_then(|()| out.flush());
}

fn ask(question: &Question) -> io::Result<Result<String, String>> {
    let path = socket().ok_or(io::ErrorKind::NotFound)?;
    let mut stream = UnixStream::connect(path)?;
    stream.set_read_timeout(Some(PATIENCE))?;
    let mut line = serde_json::to_string(question)?;
    line.push('\n');
    stream.write_all(line.as_bytes())?;
    let mut reply = String::new();
    match BufReader::new(stream).read_line(&mut reply) {
        Ok(_) => Ok(serde_json::from_str(&reply)?),
        Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
            Ok(Err("Ohdoo took too long to answer.".into()))
        }
        Err(error) => Err(error),
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn looks_where_the_app_keeps_its_files() {
        let config: serde_json::Value =
            serde_json::from_str(include_str!("../tauri.conf.json")).unwrap();
        assert_eq!(config["identifier"], super::IDENTIFIER);
    }
}

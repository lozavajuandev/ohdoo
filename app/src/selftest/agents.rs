//! An AI agent connected to the app, through a second copy of the program, as they do.

use std::{
    io::{BufRead, BufReader, Write},
    process::{Child, ChildStdin, ChildStdout, Command, Stdio},
};

use client_core::{Changes, InstanceId};
use serde_json::{Value, json};
use tauri::{AppHandle, Manager};

use super::{Outcome, Page, same, text, wait};
use crate::{
    relay,
    shell::{self, Shell},
};

struct Agent {
    child: Child,
    input: ChildStdin,
    output: BufReader<ChildStdout>,
    asked: u32,
}

impl Agent {
    fn start() -> Outcome<Self> {
        let program = std::env::current_exe().map_err(text)?;
        let mut child = Command::new(program)
            .arg("mcp")
            .env(relay::SELFTEST, std::process::id().to_string())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .map_err(text)?;
        let (input, output) = (child.stdin.take(), child.stdout.take());
        let mut agent = Self {
            child,
            input: input.ok_or("no input")?,
            output: BufReader::new(output.ok_or("no output")?),
            asked: 0,
        };
        let client = json!({ "name": "selftest", "version": "1" });
        let hello =
            json!({ "protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": client });
        let hello = agent.say("initialize", hello)?;
        same(&hello["serverInfo"]["name"], &json!("ohdoo"))?;
        Ok(agent)
    }

    fn say(&mut self, method: &str, params: Value) -> Outcome<Value> {
        self.asked += 1;
        let message =
            json!({ "jsonrpc": "2.0", "id": self.asked, "method": method, "params": params });
        writeln!(self.input, "{message}").map_err(text)?;
        let mut line = String::new();
        self.output.read_line(&mut line).map_err(text)?;
        let mut answer: Value =
            serde_json::from_str(&line).map_err(|error| format!("{error}: {line}"))?;
        same(&answer["id"], &json!(self.asked))?;
        Ok(answer["result"].take())
    }

    /// What a tool gives, or what it says went wrong.
    fn ask(&mut self, tool: &str, arguments: Value) -> Outcome<Value> {
        let answer = self.say(
            "tools/call",
            json!({ "name": tool, "arguments": arguments }),
        )?;
        let said = answer["content"][0]["text"].as_str().unwrap_or_default();
        if answer["isError"] == true {
            return Err(said.to_owned());
        }
        Ok(serde_json::from_str(said).unwrap_or_else(|_| said.into()))
    }

    fn refused(&mut self, tool: &str, arguments: Value, why: &str) -> Outcome {
        match self.ask(tool, arguments) {
            Err(said) if said.contains(why) => Ok(()),
            other => Err(format!("{tool} should say {why:?}: {other:?}")),
        }
    }
}

impl Drop for Agent {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn share(app: &AppHandle, id: InstanceId, agents: bool) -> Outcome {
    let now = app.state::<Shell>().instance(id).ok_or("no instance")?;
    let changes = Changes {
        name: now.name,
        color: now.color.unwrap_or_default(),
        kind: now.kind,
        sign_in_hosts: String::new(),
        agents,
    };
    let changed = shell::change_instance(app, id, &changes).map_err(text)?;
    changed.map_err(|error| format!("{error:?}"))
}

/// Shares some accounts and starts an agent that reaches the app.
fn connected(app: &AppHandle, accounts: &[InstanceId]) -> Outcome<Agent> {
    for id in accounts {
        share(app, *id, true)?;
    }
    let mut agent = Agent::start()?;
    wait("the door of the agents", || {
        agent.ask("list_accounts", json!({})).ok()
    })?;
    Ok(agent)
}

/// With the local pages: what an agent may see, and what it may not.
pub fn permission(app: &AppHandle, first: InstanceId, second: InstanceId) -> Outcome {
    let mut early = Agent::start()?;
    let tools = early.say("tools/list", json!({}))?;
    same(tools["tools"].as_array().map(Vec::len), Some(9))?;
    early.refused("list_accounts", json!({}), "not open")?;

    let mut agent = connected(app, &[first])?;
    let accounts = agent.ask("list_accounts", json!({}))?;
    same(accounts["accounts"].as_array().map(Vec::len), Some(1))?;
    same(&accounts["accounts"][0]["id"], &json!(first.to_string()))?;
    // The one that started before the person shared anything reaches it too.
    early.ask("list_accounts", json!({}))?;

    let order = json!({ "model": "sale.order", "ids": [7, 8] });
    let found = agent.ask("read_records", order.clone())?;
    same(&found["records"][0]["name"], &json!("S00007"))?;
    same(&found["not_there_or_not_allowed"], &json!([8]))?;
    same(found.to_string().contains("secret"), false)?;
    let with = |name: &str, value: Value| {
        let mut asked = order.clone();
        asked[name] = value;
        asked
    };
    agent.refused(
        "read_records",
        with("fields", json!(["access_token"])),
        "does not share",
    )?;
    agent.refused(
        "read_records",
        with("fields", json!(["nothing"])),
        "no field",
    )?;
    agent.refused(
        "read_records",
        with("account", json!(second.to_string())),
        "No shared account",
    )?;
    agent.refused(
        "read_records",
        json!({ "model": "ir.config_parameter", "ids": [1] }),
        "holds keys",
    )?;
    let both = json!({ "account": first.to_string(), "other_account": second.to_string(), "model": "sale.order", "id": 7 });
    agent.refused("compare_record", both.clone(), "No shared account")?;
    share(app, second, true)?;
    let compared = agent.ask("compare_record", both)?;
    same(compared["differences"].as_array().map(Vec::len), Some(2))?;

    share(app, first, false)?;
    agent.refused(
        "read_records",
        with("account", json!(first.to_string())),
        "No shared account",
    )?;
    share(app, second, false)?;
    agent.refused("list_accounts", json!({}), "not open")
}

/// The interface says what they asked for, as text.
pub fn on_screen(app: &AppHandle, interface: &Page) -> Outcome {
    shell::show(app, shell::View::Instances).map_err(text)?;
    let shown = "[...document.querySelectorAll('#agents li')].map((one) => one.innerText.replace(/\\s+/g, ' ')).join('\\n')";
    let mut seen = Ok(Value::Null);
    wait("what the agent asked", || {
        seen = interface.js(shown);
        let lines = seen.as_ref().ok()?.as_str()?;
        let first = lines.lines().next()?;
        (first.contains("sale.order") && first.contains("selftest")).then_some(())
    })
    .map_err(|error| format!("{error}: {seen:?}"))
}

/// Every tool, against a real Odoo.
pub fn tools(app: &AppHandle, first: InstanceId, second: InstanceId) -> Outcome {
    let mut agent = connected(app, &[first, second])?;
    agent.refused(
        "find_models",
        json!({ "text": "sale" }),
        "Say which account",
    )?;
    let ask = |agent: &mut Agent, tool: &str, mut arguments: Value| {
        arguments["account"] = json!(first.to_string());
        agent
            .ask(tool, arguments)
            .map_err(|error| format!("{tool}: {error}"))
    };
    let found = ask(&mut agent, "find_models", json!({ "text": "sale.order" }))?;
    same(found.to_string().contains(r#""sale.order""#), true)?;
    let fields = ask(
        &mut agent,
        "describe_model",
        json!({ "model": "sale.order", "text": "state" }),
    )?;
    let state = fields["fields"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|field| field["name"] == "state");
    same(
        state.is_some_and(|state| state["values"][0]["value"] == "draft"),
        true,
    )?;

    let orders = json!({ "model": "sale.order", "fields": ["name", "partner_id", "amount_total"], "order": "id", "limit": 5 });
    let orders = ask(&mut agent, "search_records", orders)?;
    let total = orders["total"]
        .as_u64()
        .filter(|total| *total > 0)
        .ok_or("no orders")?;
    let order = &orders["records"][0];
    same(
        order["name"].is_string() && order["partner_id"][1].is_string(),
        true,
    )?;
    let id = order["id"].as_u64().ok_or("no number")?;
    let whole = ask(
        &mut agent,
        "read_records",
        json!({ "model": "sale.order", "ids": [id] }),
    )?;
    same(&whole["records"][0]["name"], &order["name"])?;
    same(whole.to_string().contains("access_token"), false)?;

    // The groups add up to everything, in the old way of Odoo and in the new one.
    let groups = json!({
        "model": "sale.order", "group_by": ["date_order:month", "state"], "totals": ["amount_total:sum"],
        "order": "amount_total:sum desc",
    });
    let groups = ask(&mut agent, "group_records", groups)?;
    let groups = groups["groups"].as_array().ok_or("no groups")?;
    let counted: u64 = groups
        .iter()
        .filter_map(|group| group["count"].as_u64())
        .sum();
    same(counted, total)?;
    let sums: Vec<f64> = groups
        .iter()
        .filter_map(|group| group["amount_total:sum"].as_f64())
        .collect();
    same(
        (sums.len(), sums.is_sorted_by(|a, b| a >= b)),
        (groups.len(), true),
    )?;
    same(
        groups[0]["date_order:month"][0]
            .as_str()
            .is_some_and(|start| start.contains("-01")),
        true,
    )?;

    let both = json!({ "account": first.to_string(), "other_account": second.to_string(), "model": "sale.order", "id": id });
    same(
        agent.ask("compare_record", both)?["fields_compared"].is_u64(),
        true,
    )?;
    let wrong = json!({ "account": first.to_string(), "model": "sale.order", "domain": [["nothing", "=", 1]] });
    agent.refused("search_records", wrong, "answered: Invalid field")?;

    ask(
        &mut agent,
        "show_record",
        json!({ "model": "sale.order", "id": id }),
    )?;
    #[cfg(target_os = "macos")]
    if let Some(webview) = shell::active_webview(app) {
        let draw = webview.with_webview(|platform| crate::macos::draw_while_covered(&platform));
        draw.map_err(text)?;
    }
    let mut page = Ok(Value::Null);
    wait("the record on the screen", || {
        page = agent.ask("current_page", json!({}));
        let page = page.as_ref().ok()?;
        let title = page["title"].as_str()?.contains(order["name"].as_str()?);
        (title && page["model"] == "sale.order" && page["id"] == id).then_some(())
    })
    .map_err(|error| format!("{error}: {page:?}"))?;
    let shell = app.state::<Shell>();
    if let Some(tab) = shell.active_tab() {
        shell::close_tab(app, tab).map_err(text)?;
    }
    share(app, first, false)?;
    share(app, second, false)
}

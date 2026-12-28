//! The Model Context Protocol, which AI agents speak with the programs that offer them
//! tools: one JSON message a line. Only the part that a server with nothing but tools
//! needs, for the version of 2026 and for the ones before, which open with a greeting.

use serde_json::{Value, json};

const CURRENT: &str = "2026-07-28";
/// The latest goes first: it is the one for a client that asks for another.
const WITH_GREETING: [&str; 4] = ["2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05"];
const VERSION: &str = "io.modelcontextprotocol/protocolVersion";
const CLIENT: &str = "io.modelcontextprotocol/clientInfo";
const SERVER: &str = "io.modelcontextprotocol/serverInfo";
/// The tools change only with the app.
const FRESH_FOR: u32 = 3_600_000;

const UNREADABLE: i32 = -32700;
const INVALID: i32 = -32600;
const NO_SUCH_METHOD: i32 = -32601;
const BAD_PARAMETERS: i32 = -32602;
const OTHER_VERSION: i32 = -32022;

/// What the server says of itself.
pub struct About {
    pub version: &'static str,
    pub instructions: &'static str,
    pub tools: Value,
}

pub struct Server {
    about: About,
    /// As the client of a greeting calls itself.
    greeted: Option<String>,
}

#[derive(Debug, PartialEq)]
pub enum Reply {
    Nothing,
    Say(Value),
    Call(Call),
}

/// A tool that the client wants to use.
#[derive(Debug, PartialEq)]
pub struct Call {
    id: Value,
    /// Who asks, by its own word.
    pub client: String,
    pub tool: String,
    pub arguments: Value,
}

impl Call {
    /// The message with what the tool gave. A tool that could not do it says why in the
    /// same way, for the model to read it.
    pub fn answer(self, outcome: Result<String, String>) -> Value {
        let failed = outcome.is_err();
        let text = outcome.unwrap_or_else(|error| error);
        let content = json!([{ "type": "text", "text": text }]);
        good(self.id, json!({ "content": content, "isError": failed }))
    }
}

fn good(id: Value, mut result: Value) -> Value {
    // The versions before do not know this and let it pass.
    result["resultType"] = "complete".into();
    json!({ "jsonrpc": "2.0", "id": id, "result": result })
}

fn bad(id: Value, code: i32, message: &str, data: Value) -> Value {
    let mut error = json!({ "code": code, "message": message });
    if !data.is_null() {
        error["data"] = data;
    }
    json!({ "jsonrpc": "2.0", "id": id, "error": error })
}

impl Server {
    pub fn new(about: About) -> Self {
        Self {
            about,
            greeted: None,
        }
    }

    pub fn receive(&mut self, line: &str) -> Reply {
        if line.trim().is_empty() {
            return Reply::Nothing;
        }
        let Ok(message) = serde_json::from_str::<Value>(line) else {
            return Reply::Say(bad(Value::Null, UNREADABLE, "not JSON", Value::Null));
        };
        let id = message["id"].clone();
        let Some(method) = message["method"].as_str() else {
            // An answer to something, but this server never asks.
            let answers = message.get("result").or(message.get("error")).is_some();
            return if answers {
                Reply::Nothing
            } else {
                Reply::Say(bad(id, INVALID, "no method", Value::Null))
            };
        };
        if id.is_null() {
            // Something the client tells, such as that it no longer waits.
            return Reply::Nothing;
        }
        let params = &message["params"];
        let version = params["_meta"][VERSION].as_str();
        if let Some(version) = version.filter(|version| *version != CURRENT) {
            let data = json!({ "supported": [CURRENT], "requested": version });
            let text = "Unsupported protocol version";
            return Reply::Say(bad(id, OTHER_VERSION, text, data));
        }
        match method {
            "tools/call" => self.call(id, params),
            _ => Reply::Say(self.say(id, method, params)),
        }
    }

    fn say(&mut self, id: Value, method: &str, params: &Value) -> Value {
        let me = json!({ "name": "ohdoo", "title": "Ohdoo", "version": self.about.version });
        match method {
            "initialize" => {
                let named = params["clientInfo"]["name"].as_str();
                self.greeted = named.map(str::to_owned);
                let wanted = params["protocolVersion"].as_str().unwrap_or_default();
                let known = WITH_GREETING.into_iter().find(|one| *one == wanted);
                let result = json!({
                    "protocolVersion": known.unwrap_or(WITH_GREETING[0]),
                    "capabilities": { "tools": {} },
                    "serverInfo": me,
                    "instructions": self.about.instructions,
                });
                good(id, result)
            }
            "server/discover" => {
                let result = json!({
                    "supportedVersions": [CURRENT],
                    "capabilities": { "tools": {} },
                    "instructions": self.about.instructions,
                    "ttlMs": FRESH_FOR,
                    "cacheScope": "public",
                    "_meta": { SERVER: me },
                });
                good(id, result)
            }
            "ping" => good(id, json!({})),
            "tools/list" => {
                let tools = &self.about.tools;
                let result = json!({ "tools": tools, "ttlMs": FRESH_FOR, "cacheScope": "public" });
                good(id, result)
            }
            _ => bad(id, NO_SUCH_METHOD, "no such method", Value::Null),
        }
    }

    fn call(&self, id: Value, params: &Value) -> Reply {
        let tools = self.about.tools.as_array().into_iter().flatten();
        let mut names = tools.filter_map(|tool| tool["name"].as_str());
        let asked = params["name"].as_str().unwrap_or_default();
        let Some(tool) = names.find(|name| *name == asked) else {
            let text = format!("Unknown tool: {asked}");
            return Reply::Say(bad(id, BAD_PARAMETERS, &text, Value::Null));
        };
        let client = params["_meta"][CLIENT]["name"].as_str();
        let client = client.or(self.greeted.as_deref()).unwrap_or_default();
        Reply::Call(Call {
            id,
            client: client.to_owned(),
            tool: tool.to_owned(),
            arguments: match &params["arguments"] {
                Value::Null => json!({}),
                arguments => arguments.clone(),
            },
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn server() -> Server {
        Server::new(About {
            version: "1.2.3",
            instructions: "Read first.",
            tools: json!([{ "name": "list_accounts", "inputSchema": { "type": "object" } }]),
        })
    }

    fn say(server: &mut Server, message: Value) -> Value {
        match server.receive(&message.to_string()) {
            Reply::Say(answer) => answer,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn greets_the_clients_of_before() {
        let mut server = server();
        for (asked, given) in [
            ("2025-06-18", "2025-06-18"),
            ("2024-11-05", "2024-11-05"),
            // One that nobody knows yet.
            ("2031-01-01", "2025-11-25"),
        ] {
            let answer = say(
                &mut server,
                json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
                    "protocolVersion": asked, "capabilities": {}, "clientInfo": { "name": "old", "version": "1" } } }),
            );
            assert_eq!(answer["result"]["protocolVersion"], given);
            assert_eq!(answer["result"]["serverInfo"]["name"], "ohdoo");
            assert_eq!(answer["result"]["instructions"], "Read first.");
        }
        let told = json!({ "jsonrpc": "2.0", "method": "notifications/initialized" });
        assert_eq!(server.receive(&told.to_string()), Reply::Nothing);
        let listed = say(
            &mut server,
            json!({ "jsonrpc": "2.0", "id": "a", "method": "tools/list" }),
        );
        assert_eq!(listed["id"], "a");
        assert_eq!(listed["result"]["tools"][0]["name"], "list_accounts");
        let call = json!({ "jsonrpc": "2.0", "id": 3, "method": "tools/call", "params": { "name": "list_accounts" } });
        let Reply::Call(call) = server.receive(&call.to_string()) else {
            panic!("no call");
        };
        assert_eq!((call.client.as_str(), &call.arguments), ("old", &json!({})));
        let answer = call.answer(Err("no session".into()));
        assert_eq!(answer["result"]["isError"], true);
        assert_eq!(answer["result"]["content"][0]["text"], "no session");
    }

    #[test]
    fn serves_the_clients_of_now_without_a_greeting() {
        let mut server = server();
        let meta =
            |version: &str| json!({ VERSION: version, CLIENT: { "name": "new", "version": "2" } });
        let found = say(
            &mut server,
            json!({ "jsonrpc": "2.0", "id": 1, "method": "server/discover", "params": { "_meta": meta(CURRENT) } }),
        );
        let found = &found["result"];
        assert_eq!(found["supportedVersions"], json!([CURRENT]));
        assert_eq!(found["_meta"][SERVER]["version"], "1.2.3");
        assert_eq!(
            (&found["resultType"], &found["cacheScope"]),
            (&"complete".into(), &"public".into())
        );

        let call = json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": {
            "_meta": meta(CURRENT), "name": "list_accounts", "arguments": { "a": 1 } } });
        let Reply::Call(call) = server.receive(&call.to_string()) else {
            panic!("no call");
        };
        assert_eq!(
            (call.client.as_str(), &call.arguments),
            ("new", &json!({ "a": 1 }))
        );
        let answer = call.answer(Ok("[]".into()));
        assert_eq!(answer["result"]["resultType"], "complete");

        let refused = say(
            &mut server,
            json!({ "jsonrpc": "2.0", "id": 3, "method": "tools/list", "params": { "_meta": meta("1900-01-01") } }),
        );
        assert_eq!(refused["error"]["code"], OTHER_VERSION);
        assert_eq!(refused["error"]["data"]["requested"], "1900-01-01");
    }

    #[test]
    fn answers_what_it_does_not_understand() {
        let mut server = server();
        for (line, code) in [
            ("{", Some(UNREADABLE)),
            (r#"{"id":1}"#, Some(INVALID)),
            (
                r#"{"id":1,"method":"resources/list"}"#,
                Some(NO_SUCH_METHOD),
            ),
            (
                r#"{"id":1,"method":"tools/call","params":{"name":"erase"}}"#,
                Some(BAD_PARAMETERS),
            ),
            (r#"{"id":1,"method":"ping"}"#, None),
        ] {
            match server.receive(line) {
                Reply::Say(answer) => assert_eq!(
                    answer["error"]["code"].as_i64(),
                    code.map(i64::from),
                    "{line}"
                ),
                other => panic!("{line}: {other:?}"),
            }
        }
        for line in [
            "",
            r#"{"method":"notifications/cancelled"}"#,
            r#"{"id":1,"result":{}}"#,
        ] {
            assert_eq!(server.receive(line), Reply::Nothing, "{line}");
        }
        // Each message is one line, whatever is in it.
        let call = Call {
            id: 1.into(),
            client: String::new(),
            tool: String::new(),
            arguments: Value::Null,
        };
        assert!(!call.answer(Ok("a\nb".into())).to_string().contains('\n'));
    }
}

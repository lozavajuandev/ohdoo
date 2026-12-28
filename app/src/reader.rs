//! Reads records of Odoo as the person of an instance would see them. It asks from a
//! page of its own, out of sight and without any code of Odoo or permission from us,
//! that shares the session of the tabs. So it works with every tab asleep, and a page
//! cannot change what it hears.
//!
//! It cannot write: a [`Read`] is only made here, and every one of them reads.

use std::{
    collections::{BTreeMap, HashMap},
    sync::{Mutex, PoisonError},
    time::{Duration, Instant},
};

#[cfg(unix)]
use client_core::agents::{self, GroupRecords};
use client_core::{
    Instance, InstanceId,
    record::{self, ATTRIBUTES, Fields, Of, Reading, Sheet, Shown, is_name, sheet},
};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use tauri::{AppHandle, LogicalPosition, LogicalSize, Manager, Webview, WebviewUrl};

use crate::shell::{self, Shell};

/// A page that every Odoo has, that asks for no session and that runs nothing.
const HOME: &str = "web/health";
const READ: &str = include_str!("../../bridge/read.js");
/// How long Odoo has to answer.
const PATIENCE: Duration = Duration::from_secs(30);
/// How long the page of an instance stays after its last read.
const KEEP: Duration = Duration::from_secs(120);

#[derive(Default)]
pub struct Readers {
    /// When each instance was read last.
    used: Mutex<HashMap<InstanceId, Instant>>,
    tickets: Mutex<u64>,
    /// Two at once must not open the same page twice.
    opening: tokio::sync::Mutex<()>,
}

/// Why there is no answer. The interface has a text for each one.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "failed", content = "message")]
pub enum Refusal {
    SignedOut,
    /// The server is not there, or something else answers in its place.
    Unreachable,
    Late,
    /// Odoo says why, for example that the person may not see it.
    Refused(String),
}

/// One request that changes nothing in Odoo.
#[derive(Clone, Debug, Serialize)]
pub struct Read {
    path: String,
    params: Value,
}

impl Read {
    /// `method` is one of the few below, never a word from outside.
    fn of_model(model: &str, method: &str, args: Value, kwargs: Value) -> Result<Self, Refusal> {
        if !is_name(model) {
            return Err(Refusal::Refused(format!("{model:?} is not a model")));
        }
        Ok(Self {
            path: format!("/web/dataset/call_kw/{model}/{method}"),
            params: json!({ "model": model, "method": method, "args": args, "kwargs": kwargs }),
        })
    }

    pub fn fields(model: &str) -> Result<Self, Refusal> {
        let kwargs = json!({ "attributes": ATTRIBUTES });
        Self::of_model(model, "fields_get", json!([]), kwargs)
    }

    /// The ones that exist, with files as their size.
    pub fn records(
        model: &str,
        ids: &[u64],
        fields: &[String],
        context: &Value,
    ) -> Result<Self, Refusal> {
        let domain = json!([[["id", "in", ids]]]);
        let mut context = context.clone();
        context["bin_size"] = true.into();
        // Archived records are records too.
        context["active_test"] = false.into();
        let kwargs = json!({ "fields": fields, "context": context });
        Self::of_model(model, "search_read", domain, kwargs)
    }

    /// `page` says how many, and how many to skip.
    #[cfg(unix)]
    pub fn search(
        model: &str,
        domain: &Value,
        fields: &[String],
        order: Option<&str>,
        (limit, offset): (u64, u64),
        context: &Value,
    ) -> Result<Self, Refusal> {
        let kwargs = json!({
            "domain": domain, "fields": fields, "limit": limit, "offset": offset,
            "order": order, "context": context,
        });
        Self::of_model(model, "search_read", json!([]), kwargs)
    }

    #[cfg(unix)]
    pub fn count(model: &str, domain: &Value, context: &Value) -> Result<Self, Refusal> {
        let kwargs = json!({ "context": context });
        Self::of_model(model, "search_count", json!([domain]), kwargs)
    }

    /// The models that the person may read. The list itself is only for administrators.
    #[cfg(unix)]
    pub fn models(context: &Value) -> Result<Self, Refusal> {
        let kwargs = json!({ "context": context });
        Self::of_model("ir.model", "get_available_models", json!([]), kwargs)
    }

    /// How many records there are in each group, and what they add up to.
    #[cfg(unix)]
    pub fn groups(asked: &GroupRecords, described: &Described) -> Result<Self, Refusal> {
        let GroupRecords {
            model,
            domain,
            group_by,
            totals,
            limit,
            order,
            ..
        } = asked;
        let context = &described.context;
        if agents::groups_with_format(described.version) {
            let mut aggregates = totals.clone();
            aggregates.push("__count".into());
            let kwargs = json!({
                "domain": domain, "groupby": group_by, "aggregates": aggregates,
                "limit": limit, "order": order, "context": context,
            });
            return Self::of_model(model, "formatted_read_group", json!([]), kwargs);
        }
        let order = order.as_deref();
        let order = order.map(|order| agents::order_of_before(order, totals));
        let kwargs = json!({
            "domain": domain, "groupby": group_by, "fields": totals, "lazy": false,
            "limit": limit, "orderby": order.unwrap_or_default(), "context": context,
        });
        Self::of_model(model, "read_group", json!([]), kwargs)
    }

    /// The action behind a name in an address.
    pub fn action(name: &str) -> Result<Self, Refusal> {
        if !is_name(name) {
            return Err(Refusal::Refused(format!("{name:?} is not an action")));
        }
        Ok(Self {
            path: "/web/action/load".into(),
            params: json!({ "action_id": name }),
        })
    }

    /// Who is signed in, and in which language.
    pub fn session() -> Self {
        Self {
            path: "/web/session/get_session_info".into(),
            params: json!({}),
        }
    }
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Answer {
    Good { result: Value },
    Bad(Refusal),
}

/// Asks everything at once and gives the answers in the same order.
pub async fn read(
    app: &AppHandle,
    instance: InstanceId,
    reads: &[Read],
) -> Result<Vec<Result<Value, Refusal>>, Refusal> {
    let page = page(app, instance).await?;
    let ticket = {
        let readers = app.state::<Readers>();
        let mut last = lock(&readers.tickets);
        *last += 1;
        *last
    };
    let requests = serde_json::to_string(reads).map_err(|_| Refusal::Unreachable)?;
    let patience = PATIENCE.as_millis();
    let start = format!("({READ})({ticket}, {requests}, {patience})");
    let started = shell::ask(&page, &start, PATIENCE).await;
    started.ok_or(Refusal::Unreachable)?;
    let pick = format!(
        "(() => {{ const desk = window[Symbol.for('ohdoo.reads')];
            const answers = desk?.get({ticket}); desk?.delete({ticket}); return answers ?? null; }})()"
    );
    let deadline = Instant::now() + PATIENCE + Duration::from_secs(2);
    let mut pause = Duration::from_millis(10);
    while Instant::now() < deadline {
        tokio::time::sleep(pause).await;
        pause = (pause * 2).min(Duration::from_millis(100));
        let picked = shell::ask(&page, &pick, PATIENCE).await;
        let picked: Option<String> = picked.and_then(|text| serde_json::from_str(&text).ok()?);
        if let Some(answers) = picked {
            let answers: Vec<Answer> =
                serde_json::from_str(&answers).map_err(|_| Refusal::Unreachable)?;
            let answers = answers.into_iter().map(|answer| match answer {
                Answer::Good { result } => Ok(result),
                Answer::Bad(refusal) => Err(refusal),
            });
            return Ok(answers.collect());
        }
    }
    Err(Refusal::Late)
}

async fn read_one(app: &AppHandle, instance: InstanceId, one: Read) -> Result<Value, Refusal> {
    let mut answers = read(app, instance, &[one]).await?;
    answers.pop().ok_or(Refusal::Unreachable)?
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

pub fn label(instance: InstanceId) -> String {
    // Not `tab-…`: those may call the app.
    format!("reader-{instance}")
}

/// The page that asks for an instance, which stays a while for the next time.
async fn page(app: &AppHandle, id: InstanceId) -> Result<Webview, Refusal> {
    let readers = app.state::<Readers>();
    let _opening = readers.opening.lock().await;
    let instance = app.state::<Shell>().instance(id);
    let instance = instance.ok_or(Refusal::Unreachable)?;
    lock(&readers.used).insert(id, Instant::now());
    let webview = match app.get_webview(&label(id)) {
        Some(open) => open,
        None => open(app, &instance).map_err(|_| Refusal::Unreachable)?,
    };
    // Something else in its place, such as a page to sign in to the network, has
    // another origin.
    let origin = serde_json::Value::from(instance.address.origin().ascii_serialization());
    let ready = format!("location.origin === {origin} && document.readyState !== 'loading'");
    let deadline = Instant::now() + PATIENCE;
    while Instant::now() < deadline {
        if shell::ask(&webview, &ready, PATIENCE).await.as_deref() == Some("true") {
            return Ok(webview);
        }
        tokio::time::sleep(Duration::from_millis(30)).await;
    }
    // The next time starts again.
    let _ = webview.close();
    Err(Refusal::Unreachable)
}

/// Not for the main thread: creating a webview there deadlocks Windows. The commands
/// that get here are async.
fn open(app: &AppHandle, instance: &Instance) -> tauri::Result<Webview> {
    let home = instance
        .address
        .join(HOME)
        .unwrap_or_else(|_| instance.address.clone());
    let only = home.clone();
    let builder = tauri::WebviewBuilder::new(label(instance.id), WebviewUrl::External(home))
        .on_navigation(move |url| *url == only)
        .on_new_window(|_, _| tauri::webview::NewWindowResponse::Deny)
        .on_download(|_, _| false)
        .focused(false);
    let size = LogicalSize::new(200.0, 100.0);
    // Next to the window, like the tabs that wait in the background.
    let place = LogicalPosition::new(-size.width, 0.0);
    let webview =
        shell::window(app)?.add_child(shell::with_profile(app, builder, instance)?, place, size)?;
    #[cfg(target_os = "macos")]
    webview.with_webview(|platform| crate::macos::send_to_back(&platform))?;
    Ok(webview)
}

/// Closes the page of an instance. Its profile cannot go while it is open.
pub fn close(app: &AppHandle, instance: InstanceId) {
    lock(&app.state::<Readers>().used).remove(&instance);
    if let Some(webview) = app.get_webview(&label(instance)) {
        let _ = webview.close();
    }
}

/// Closes the pages that nobody has used for a while.
pub async fn tidy(app: AppHandle) {
    loop {
        tokio::time::sleep(Duration::from_secs(30)).await;
        let readers = app.state::<Readers>();
        let _opening = readers.opening.lock().await;
        let idle: Vec<InstanceId> = {
            let used = lock(&readers.used);
            let idle = used.iter().filter(|(_, last)| last.elapsed() > KEEP);
            idle.map(|(instance, _)| *instance).collect()
        };
        for instance in idle {
            close(&app, instance);
        }
    }
}

/// The fields of a model as an account has them.
pub struct Described {
    pub fields: Fields,
    /// The language and the time zone of the person: what they read should look like
    /// what they see.
    pub context: Value,
    /// Of Odoo, such as 19.
    #[cfg(unix)]
    pub version: u64,
}

pub async fn described(
    app: &AppHandle,
    instance: InstanceId,
    model: &str,
) -> Result<Described, Refusal> {
    let reads = [Read::session(), Read::fields(model)?];
    let mut answers = read(app, instance, &reads).await?.into_iter();
    let (Some(session), Some(fields)) = (answers.next(), answers.next()) else {
        return Err(Refusal::Unreachable);
    };
    let session = session?;
    let mut context = json!({});
    for name in ["lang", "tz"] {
        if let Some(value) = session["user_context"][name].as_str() {
            context[name] = value.into();
        }
    }
    Ok(Described {
        fields: parsed(fields?)?,
        context,
        // Odoo Online says `saas~18.3`.
        #[cfg(unix)]
        version: agents::version(&session["server_version_info"][0]),
    })
}

fn parsed<T: serde::de::DeserializeOwned>(value: Value) -> Result<T, Refusal> {
    serde_json::from_value(value).map_err(|_| Refusal::Refused("unexpected answer".into()))
}

/// The model of what an address shows.
pub async fn model_of(app: &AppHandle, instance: InstanceId, of: &Of) -> Result<String, Refusal> {
    match of {
        Of::Model(model) => Ok(model.clone()),
        Of::Action(name) => {
            let action = read_one(app, instance, Read::action(name)?).await?;
            let model = action["res_model"].as_str().map(str::to_owned);
            model.ok_or_else(|| Refusal::Refused(format!("{name} shows no records")))
        }
    }
}

/// Everything that the database of an instance keeps of a record.
pub async fn record(
    app: &AppHandle,
    instance: InstanceId,
    model: &str,
    id: u64,
) -> Result<Reading, Refusal> {
    let described = described(app, instance, model).await?;
    let (fields, context) = (described.fields, described.context);
    let wanted = record::to_read(&fields);
    let found = Read::records(model, &[id], &wanted, &context)?;
    let found: Vec<Map<String, Value>> = parsed(read_one(app, instance, found).await?)?;
    let Some(mut values) = found.into_iter().next() else {
        return Ok(Reading {
            fields,
            ..Reading::default()
        });
    };
    values.remove("id");
    let lists = record::to_name(&fields, &values);
    let named = ["display_name", "write_date"].map(str::to_owned);
    let reads = lists.iter().map(|(model, ids)| {
        let ids: Vec<u64> = ids.iter().copied().collect();
        Read::records(model, &ids, &named, &context)
    });
    let reads = reads.collect::<Result<Vec<_>, _>>()?;
    let mut names = BTreeMap::new();
    if !reads.is_empty() {
        let answers = read(app, instance, &reads).await?;
        for (model, answer) in lists.into_keys().zip(answers) {
            // The person may see a list and not what is in it. Then its numbers do.
            let Ok(Value::Array(records)) = answer else {
                continue;
            };
            let named = records.into_iter().filter_map(|record| {
                let id = record["id"].as_u64()?;
                Some((id, serde_json::from_value(record).ok()?))
            });
            names.insert(model, named.collect());
        }
    }
    Ok(Reading {
        fields,
        values: Some(values),
        names,
    })
}

/// Which instance gave no answer, and why.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Failure {
    pub instance: InstanceId,
    #[serde(flatten)]
    pub refusal: Refusal,
}

/// The fields of a record, next to those of the same one in another instance if there
/// is one to compare with.
pub async fn compare(
    app: &AppHandle,
    instance: InstanceId,
    shown: &Shown,
    with: Option<InstanceId>,
) -> Result<Sheet, Failure> {
    let of = |instance| move |refusal| Failure { instance, refusal };
    let mine = of(instance);
    let model = model_of(app, instance, &shown.of).await.map_err(mine)?;
    let id = shown.id;
    // Both at once: a server that is far takes a while.
    let right = with.map(|other| {
        let (app, model) = (app.clone(), model.clone());
        let read = async move { record(&app, other, &model, id).await };
        (other, tauri::async_runtime::spawn(read))
    });
    let left = record(app, instance, &model, id).await;
    let Some((other, right)) = right else {
        return Ok(sheet(&model, id, &left.map_err(mine)?, None));
    };
    let right = right.await.unwrap_or(Err(Refusal::Unreachable));
    let (left, right) = (left.map_err(mine)?, right.map_err(of(other))?);
    Ok(sheet(&model, id, &left, Some(&right)))
}

#[cfg(test)]
mod tests {
    use super::{Answer, Read, Refusal};

    #[test]
    fn asks_only_about_what_has_a_name() {
        for model in ["../../session/destroy", "a/b", "a?b", "", "res partner"] {
            assert!(Read::fields(model).is_err(), "{model}");
            assert!(Read::action(model).is_err(), "{model}");
        }
        let read = Read::fields("res.partner").unwrap();
        assert_eq!(read.path, "/web/dataset/call_kw/res.partner/fields_get");
    }

    #[test]
    fn reads_every_answer_of_the_page() {
        let read = |text: &str| serde_json::from_str::<Answer>(text).unwrap();
        assert!(matches!(read(r#"{"result":null}"#), Answer::Good { .. }));
        for (text, refusal) in [
            (r#"{"failed":"signed_out"}"#, Refusal::SignedOut),
            (r#"{"failed":"late"}"#, Refusal::Late),
            (r#"{"failed":"unreachable"}"#, Refusal::Unreachable),
            (
                r#"{"failed":"refused","message":"no"}"#,
                Refusal::Refused("no".into()),
            ),
        ] {
            assert!(
                matches!(read(text), Answer::Bad(found) if found == refusal),
                "{text}"
            );
        }
    }
}

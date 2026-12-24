//! Answers the AI agents that the person connects. An agent starts a second copy of this
//! program, the relay in `relay.rs`, and each question comes from there through a socket
//! that only this user can open. It is there only while some account is shared.
//!
//! What an agent may ask is in the core. Here every answer comes from the reader, which
//! cannot write, and only of accounts that are shared at that moment.

use std::{
    path::PathBuf,
    sync::{Mutex, PoisonError},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use client_core::{
    Instance, InstanceId, Kind, RateLimiter,
    agents::{self, Account, Entry, Request, choose, listed},
    record::{self, is_name},
};
use serde_json::{Map, Value, json};
use tauri::{AppHandle, Manager};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    net::{UnixListener, UnixStream},
    sync::Semaphore,
};

use crate::{
    reader::{self, Read, Refusal},
    relay::{self, Question},
    shell::{self, Shell},
};

/// An agent can ask many things at once, and Odoo also has the person to serve.
const AT_ONCE: usize = 4;
/// The most bytes of a question.
const LONGEST: u64 = 1 << 20;
const MOST_MODELS: usize = 50;

pub struct Agents {
    /// Set while the socket is there.
    serving: Mutex<Option<tauri::async_runtime::JoinHandle<()>>>,
    slots: Semaphore,
    shows: Mutex<RateLimiter>,
}

impl Default for Agents {
    fn default() -> Self {
        Self {
            serving: Mutex::default(),
            slots: Semaphore::new(AT_ONCE),
            shows: Mutex::new(RateLimiter::new(5, Duration::from_secs(2))),
        }
    }
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Opens the socket, or closes it, when the accounts that agents may read change.
pub fn update(app: &AppHandle) {
    let share = !shared(app).is_empty();
    let agents = app.state::<Agents>();
    let mut serving = lock(&agents.serving);
    match serving.take() {
        Some(task) if !share => task.abort(),
        None if share => *serving = Some(tauri::async_runtime::spawn(serve(app.clone()))),
        same => *serving = same,
    }
}

async fn serve(app: AppHandle) {
    let listener = relay::socket().and_then(|path| open(&path).ok());
    shell::set_agents_out(&app, listener.is_none());
    let Some(listener) = listener else { return };
    loop {
        match listener.accept().await {
            Ok((stream, _)) => {
                tauri::async_runtime::spawn(converse(app.clone(), stream));
            }
            // Too many open files, for example.
            Err(_) => tokio::time::sleep(Duration::from_secs(1)).await,
        }
    }
}

fn open(path: &PathBuf) -> std::io::Result<UnixListener> {
    use std::{fs, io, os::unix::fs::DirBuilderExt, os::unix::net};
    let folder = path.parent().unwrap_or(path);
    if !folder.is_dir() {
        // Nobody else gets as far as the socket.
        let mut builder = fs::DirBuilder::new();
        builder.recursive(true).mode(0o700).create(folder)?;
    }
    if net::UnixStream::connect(path).is_ok() {
        // Another copy of the app, which was here before.
        return Err(io::ErrorKind::AddrInUse.into());
    }
    // What is left of the last time.
    if let Err(error) = fs::remove_file(path)
        && error.kind() != io::ErrorKind::NotFound
    {
        return Err(error);
    }
    UnixListener::bind(path)
}

/// One question and its answer, a line each.
async fn converse(app: AppHandle, stream: UnixStream) {
    let (read, mut write) = stream.into_split();
    let mut line = String::new();
    let read = BufReader::new(read.take(LONGEST))
        .read_line(&mut line)
        .await;
    if read.is_err() {
        return;
    }
    let reply: Result<String, String> = match serde_json::from_str(&line) {
        Ok(question) => answer(&app, question).await,
        Err(_) => Err("Ohdoo did not understand the question".into()),
    };
    if let Ok(mut reply) = serde_json::to_string(&reply) {
        reply.push('\n');
        let _ = write.write_all(reply.as_bytes()).await;
    }
}

async fn answer(app: &AppHandle, question: Question) -> Result<String, String> {
    let (account, about) = agents::about(&question.arguments);
    let account = choose(&shared(app), account).ok().map(|account| account.id);
    let now = SystemTime::now().duration_since(UNIX_EPOCH);
    let mut entry = Entry {
        client: question.client,
        tool: question.tool,
        account,
        about: about.to_owned(),
        at: now.map_or(0, |now| now.as_millis() as u64),
        failed: false,
    };
    let outcome = match agents::parse(&entry.tool, question.arguments) {
        Ok(request) => {
            let agents = app.state::<Agents>();
            let _slot = agents.slots.acquire().await;
            Box::pin(run(app, &request)).await
        }
        Err(wrong) => Err(wrong),
    };
    entry.failed = outcome.is_err();
    // Also what they did not get: the person may want to know that they tried.
    shell::note_agent(app, entry);
    outcome
}

fn instances(app: &AppHandle) -> Vec<Instance> {
    let instances = app.state::<Shell>().snapshot().instances;
    instances.into_iter().filter(|one| one.agents).collect()
}

fn shared(app: &AppHandle) -> Vec<Account<InstanceId>> {
    let account = |one: Instance| Account {
        id: one.id,
        name: one.name,
    };
    instances(app).into_iter().map(account).collect()
}

/// What a tool needs of the account it reads.
struct Desk<'a> {
    app: &'a AppHandle,
    account: Account<InstanceId>,
}

impl<'a> Desk<'a> {
    fn of(app: &'a AppHandle, asked: Option<&str>) -> Result<Self, String> {
        let account = choose(&shared(app), asked)?.clone();
        Ok(Self { app, account })
    }

    /// Why there is no answer, for the agent to do something about it.
    fn why(&self, refusal: Refusal) -> String {
        let name = &self.account.name;
        match refusal {
            Refusal::SignedOut => format!(
                "The person is not signed in to {name}. Ask them to open it in Ohdoo and sign in."
            ),
            Refusal::Unreachable => format!("The server of {name} did not answer."),
            Refusal::Late => format!("{name} took too long. Ask for less."),
            Refusal::Refused(message) => format!("{name} answered: {message}"),
        }
    }

    async fn described(&self, model: &str) -> Result<reader::Described, String> {
        let described = reader::described(self.app, self.account.id, model).await;
        described.map_err(|refusal| self.why(refusal))
    }

    async fn ask<const N: usize>(
        &self,
        reads: [Result<Read, Refusal>; N],
    ) -> Result<[Value; N], String> {
        let reads: Result<Vec<Read>, Refusal> = reads.into_iter().collect();
        let reads = reads.map_err(|refusal| self.why(refusal))?;
        let answers = reader::read(self.app, self.account.id, &reads).await;
        let answers = answers.and_then(|answers| answers.into_iter().collect());
        let answers: Vec<Value> = answers.map_err(|refusal| self.why(refusal))?;
        answers
            .try_into()
            .map_err(|_| self.why(Refusal::Unreachable))
    }

    fn about(&self, model: &str) -> Value {
        json!({ "account": self.account.name, "model": model })
    }
}

/// The fields that the agent names, if they are there and hold no file.
fn known(described: &reader::Described, model: &str, names: &[String]) -> Result<(), String> {
    for name in names {
        let field = name.split(':').next().unwrap_or(name);
        match described.fields.get(field) {
            None => {
                return Err(format!(
                    "{model} has no field {field:?}, or the person may not see it. describe_model lists them."
                ));
            }
            Some(known) if known.kind == "binary" => {
                return Err(format!(
                    "{field} holds a file, and Ohdoo does not share files with agents."
                ));
            }
            Some(_) => {}
        }
    }
    Ok(())
}

async fn run(app: &AppHandle, request: &Request) -> Result<String, String> {
    match request {
        Request::ListAccounts(_) => list_accounts(app),
        Request::CurrentPage(_) => current_page(app).await,
        Request::FindModels(asked) => {
            let desk = Desk::of(app, asked.account.as_deref())?;
            let [models] = desk.ask([Read::models(&json!({}))]).await?;
            Ok(find_models(&desk, &models, &asked.text))
        }
        Request::DescribeModel(asked) => {
            let desk = Desk::of(app, asked.account.as_deref())?;
            let described = desk.described(&asked.model).await?;
            let text = asked.text.as_deref().unwrap_or_default();
            Ok(describe_model(&desk, &described, &asked.model, text))
        }
        Request::SearchRecords(asked) => search_records(app, asked).await,
        Request::ReadRecords(asked) => read_records(app, asked).await,
        Request::GroupRecords(asked) => group_records(app, asked).await,
        Request::CompareRecord(asked) => compare_record(app, asked).await,
        Request::ShowRecord(asked) => show_record(app, asked),
    }
}

fn list_accounts(app: &AppHandle) -> Result<String, String> {
    let account = |one: &Instance| {
        let environment = match one.kind {
            Kind::Production => "production",
            Kind::Test => "test copy",
            Kind::Unmarked => "the person did not say",
        };
        json!({ "id": one.id.to_string(), "name": one.name, "address": one.address, "environment": environment })
    };
    let accounts: Vec<Value> = instances(app).iter().map(account).collect();
    if accounts.is_empty() {
        return Err(agents::NOTHING_SHARED.into());
    }
    Ok(listed(json!({}), "accounts", accounts))
}

async fn current_page(app: &AppHandle) -> Result<String, String> {
    let tab = {
        let snapshot = app.state::<Shell>().snapshot();
        let mut tabs = snapshot.tabs.into_iter();
        tabs.find(|tab| Some(tab.id) == snapshot.active)
    };
    let tab = tab.ok_or("The person has no page open in Ohdoo.")?;
    let shared = shared(app);
    let account = shared.iter().find(|account| account.id == tab.instance);
    let account = account
        .ok_or("The page in front is of an account that the person does not share with agents.")?;
    let page = shell::address(app, tab.id).unwrap_or(tab.url);
    let mut about = json!({ "account": account.name, "title": tab.title, "path": page.path() });
    if let Some(shown) = record::shown(&page) {
        let model = reader::model_of(app, tab.instance, &shown.of).await;
        if let Ok(model) = model
            && !agents::is_off_limits(&model)
        {
            about["model"] = model.into();
            about["id"] = shown.id.into();
        }
    }
    Ok(about.to_string())
}

fn matches(text: &str, wanted: &str) -> bool {
    let text = text.to_lowercase();
    let mut words = wanted.split_whitespace();
    words.all(|word| text.contains(&word.to_lowercase()))
}

fn find_models(desk: &Desk<'_>, models: &Value, text: &str) -> String {
    let models = models.as_array().into_iter().flatten().filter_map(|one| {
        let (model, name) = (one["model"].as_str()?, one["display_name"].as_str()?);
        let good = !agents::is_off_limits(model) && matches(&format!("{model} {name}"), text);
        good.then(|| json!({ "model": model, "name": name }))
    });
    let models: Vec<Value> = models.collect();
    let mut about = json!({ "account": desk.account.name, "found": models.len() });
    if models.is_empty() {
        about["note"] = "Try another word, in the language of the person or in English, as in the technical name.".into();
    }
    let models = models.into_iter().take(MOST_MODELS);
    listed(about, "models", models.collect())
}

fn describe_model(
    desk: &Desk<'_>,
    described: &reader::Described,
    model: &str,
    text: &str,
) -> String {
    let fields = described.fields.iter().filter(|(name, field)| {
        !agents::is_private(name) && matches(&format!("{name} {}", field.label), text)
    });
    let fields = fields.map(|(name, field)| {
        let mut about = json!({ "name": name, "label": field.label, "type": field.kind });
        if let Some(relation) = &field.relation {
            about["of"] = relation.as_str().into();
        }
        if !field.selection.is_empty() {
            let values = field.selection.iter();
            let values = values.map(|(value, label)| json!({ "value": value, "label": label }));
            about["values"] = values.collect();
        }
        if !field.store {
            // Odoo works it out each time, and most of those cannot be searched.
            about["stored"] = false.into();
        }
        about
    });
    listed(desk.about(model), "fields", fields.collect())
}

async fn search_records(app: &AppHandle, asked: &agents::SearchRecords) -> Result<String, String> {
    let desk = Desk::of(app, asked.account.as_deref())?;
    let described = desk.described(&asked.model).await?;
    known(&described, &asked.model, &asked.fields)?;
    let name = ["display_name".to_owned()];
    let fields = if asked.fields.is_empty() {
        &name[..]
    } else {
        &asked.fields
    };
    let (model, context) = (&asked.model, &described.context);
    let page = (asked.limit, asked.offset);
    let reads = [
        Read::search(
            model,
            &asked.domain,
            fields,
            asked.order.as_deref(),
            page,
            context,
        ),
        Read::count(model, &asked.domain, context),
    ];
    let [records, total] = desk.ask(reads).await?;
    let mut about = desk.about(model);
    about["total"] = total;
    about["offset"] = asked.offset.into();
    let records = records.as_array().cloned().unwrap_or_default();
    Ok(listed(about, "records", records))
}

async fn read_records(app: &AppHandle, asked: &agents::ReadRecords) -> Result<String, String> {
    let desk = Desk::of(app, asked.account.as_deref())?;
    let described = desk.described(&asked.model).await?;
    known(&described, &asked.model, &asked.fields)?;
    let everything = asked.fields.is_empty();
    let mut fields = asked.fields.clone();
    if everything {
        fields = record::to_read(&described.fields);
        fields.retain(|name| !agents::is_private(name));
    }
    let read = Read::records(&asked.model, &asked.ids, &fields, &described.context);
    let [records] = desk.ask([read]).await?;
    let records: Vec<Map<String, Value>> = serde_json::from_value(records).unwrap_or_default();
    let there: Vec<u64> = records
        .iter()
        .filter_map(|one| one["id"].as_u64())
        .collect();
    let mut about = desk.about(&asked.model);
    let missing: Vec<u64> = asked
        .ids
        .iter()
        .copied()
        .filter(|id| !there.contains(id))
        .collect();
    if !missing.is_empty() {
        about["not_there_or_not_allowed"] = json!(missing);
    }
    let records = records.into_iter().map(|one| {
        if everything {
            agents::filled(one)
        } else {
            one.into()
        }
    });
    Ok(listed(about, "records", records.collect()))
}

async fn group_records(app: &AppHandle, asked: &agents::GroupRecords) -> Result<String, String> {
    let desk = Desk::of(app, asked.account.as_deref())?;
    let described = desk.described(&asked.model).await?;
    known(&described, &asked.model, &asked.group_by)?;
    known(&described, &asked.model, &asked.totals)?;
    let read = Read::groups(asked, &described);
    let [found] = desk.ask([read]).await?;
    let groups = agents::groups(&found, &asked.group_by, &asked.totals);
    let mut about = desk.about(&asked.model);
    if groups.len() as u64 >= asked.limit {
        about["more"] = "There may be more groups than the limit.".into();
    }
    Ok(listed(about, "groups", groups))
}

async fn compare_record(app: &AppHandle, asked: &agents::CompareRecord) -> Result<String, String> {
    let one = Desk::of(app, Some(&asked.account))?;
    let other = Desk::of(app, Some(&asked.other_account))?;
    if one.account.id == other.account.id {
        return Err("Both are the same account.".into());
    }
    let shown = record::Shown {
        of: record::Of::Model(asked.model.clone()),
        id: asked.id,
    };
    let sheet = reader::compare(app, one.account.id, &shown, Some(other.account.id)).await;
    let sheet = sheet.map_err(|failure| {
        let of = if failure.instance == one.account.id {
            &one
        } else {
            &other
        };
        of.why(failure.refusal)
    })?;
    // Two accounts can have one name, and then only the number tells them apart.
    let names = if one.account.name == other.account.name {
        [one.account.id.to_string(), other.account.id.to_string()]
    } else {
        [one.account.name, other.account.name]
    };
    Ok(agents::differences(&sheet, [&names[0], &names[1]]))
}

fn show_record(app: &AppHandle, asked: &agents::ShowRecord) -> Result<String, String> {
    let desk = Desk::of(app, asked.account.as_deref())?;
    if !lock(&app.state::<Agents>().shows).allow(Instant::now()) {
        return Err("Too many at once. Show one record at a time.".into());
    }
    let instance = app.state::<Shell>().instance(desk.account.id);
    let page = instance.and_then(|one| agents::page(&one.address, &asked.model, asked.id));
    let page = page
        .filter(|_| is_name(&asked.model))
        .ok_or("No such page.")?;
    let failed = |error: tauri::Error| error.to_string();
    shell::open_tab(app, desk.account.id, page).map_err(failed)?;
    shell::come_forward(app).map_err(failed)?;
    Ok(format!(
        "{} {} is open in Ohdoo, in {}.",
        asked.model, asked.id, desk.account.name
    ))
}

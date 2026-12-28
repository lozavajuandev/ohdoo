//! Which record a page of Odoo shows, what its fields hold, and how it differs
//! from the same record in another account.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use url::Url;

/// What an address says of a record. Most say the action that opened it, and only
/// the server knows of which model that action is.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Of {
    Model(String),
    Action(String),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Shown {
    pub of: Of,
    pub id: u64,
}

/// The record in an address such as `/odoo/sales/7`, or `#model=sale.order&id=7` up
/// to Odoo 17. `None` for a list, a report or a record nobody has saved yet.
pub fn shown(page: &Url) -> Option<Shown> {
    let mut parts = page.path_segments()?.filter(|part| !part.is_empty());
    if parts.next() == Some("odoo") {
        let parts: Vec<&str> = parts.collect();
        let [.., action, id] = parts[..] else {
            return None;
        };
        let id = number(id)?;
        let of = match (action.strip_prefix("m-"), action.strip_prefix("action-")) {
            (Some(model), _) => Of::Model(model.to_owned()),
            (_, Some(action)) => Of::Action(action.to_owned()),
            _ if number(action).is_some() => return None,
            _ if action.contains('.') => Of::Model(action.to_owned()),
            _ => Of::Action(action.to_owned()),
        };
        let (Of::Model(name) | Of::Action(name)) = &of;
        return is_name(name).then_some(Shown { of, id });
    }
    let pairs: BTreeMap<_, _> = [page.query(), page.fragment()]
        .into_iter()
        .flatten()
        .flat_map(|text| url::form_urlencoded::parse(text.as_bytes()))
        .collect();
    let model = pairs.get("model").filter(|model| is_name(model))?;
    Some(Shown {
        of: Of::Model(model.to_string()),
        id: number(pairs.get("id")?)?,
    })
}

fn number(text: &str) -> Option<u64> {
    text.parse().ok().filter(|id| *id > 0)
}

/// Of a model, a field or an action. It goes in the address of a request, so
/// nothing else passes.
pub fn is_name(text: &str) -> bool {
    let known = |c: char| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-');
    (1..=128).contains(&text.len()) && text.chars().all(known)
}

/// A field whose value lets someone in somewhere. Odoo keeps most of them from
/// whoever is not an administrator, but the person may be one.
pub fn is_secret(field: &str) -> bool {
    const PARTS: [&str; 10] = [
        "password",
        "passwd",
        "secret",
        "token",
        "api_key",
        "apikey",
        "private_key",
        "smtp_pass",
        "totp",
        "credential",
    ];
    let field = field.to_ascii_lowercase();
    PARTS.iter().any(|part| field.contains(part))
}

/// What Odoo says of a field.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
pub struct Field {
    #[serde(rename = "string", default)]
    pub label: String,
    #[serde(rename = "type", default)]
    pub kind: String,
    #[serde(default)]
    pub store: bool,
    #[serde(default)]
    pub company_dependent: bool,
    #[serde(default)]
    pub relation: Option<String>,
    /// Where it comes from, if it is of another record.
    #[serde(default)]
    pub related: Option<String>,
    #[serde(default)]
    pub selection: Vec<(Value, String)>,
}

pub type Fields = BTreeMap<String, Field>;

/// The attributes to ask for a [`Field`].
pub const ATTRIBUTES: [&str; 7] = [
    "string",
    "type",
    "store",
    "company_dependent",
    "relation",
    "related",
    "selection",
];

impl Field {
    fn is_list(&self) -> bool {
        matches!(self.kind.as_str(), "one2many" | "many2many")
    }

    /// A product has the name and the price of its template, and Odoo describes them as
    /// taken from there, under the same name. For the person they are of the product.
    fn is_inherited(&self, name: &str) -> bool {
        let related = self
            .related
            .as_deref()
            .and_then(|from| from.split_once('.'));
        related.is_some_and(|(_, field)| field == name)
    }

    /// What a database keeps. The rest Odoo works out each time, slowly at times, and
    /// messages and files are not what tells two records apart.
    fn is_kept(&self, name: &str) -> bool {
        let of_chat = |relation: &str| relation.starts_with("mail.") || relation == "rating.rating";
        (self.store || self.company_dependent || self.is_inherited(name))
            && self.kind != "binary"
            && !self.relation.as_deref().is_some_and(of_chat)
    }
}

/// These say who wrote and when, which goes in the heading.
const OF_THE_HEADING: [&str; 7] = [
    "id",
    "display_name",
    "create_date",
    "create_uid",
    "write_date",
    "write_uid",
    "__last_update",
];

/// The fields to read of a record, the ones of the heading included.
pub fn to_read(fields: &Fields) -> Vec<String> {
    let kept = fields.iter().filter(|(name, field)| {
        field.is_kept(name) && !is_secret(name) && !OF_THE_HEADING.contains(&name.as_str())
    });
    let heading = ["display_name", "create_date", "write_date"].into_iter();
    let heading = heading.filter(|name| fields.contains_key(*name));
    heading
        .map(str::to_owned)
        .chain(kept.map(|(name, _)| name.clone()))
        .collect()
}

/// A list can have thousands of records, and nobody reads that many names.
pub const MOST_NAMED: usize = 50;

/// The records in the lists of a record, by model, whose names are worth reading.
pub fn to_name(fields: &Fields, values: &Map<String, Value>) -> BTreeMap<String, BTreeSet<u64>> {
    let mut wanted: BTreeMap<String, BTreeSet<u64>> = BTreeMap::new();
    for (name, value) in values {
        let field = fields.get(name).filter(|field| field.is_list());
        if let Some(relation) = field.and_then(|field| field.relation.clone()) {
            let ids = numbers(value).take(MOST_NAMED);
            wanted.entry(relation).or_default().extend(ids);
        }
    }
    wanted.retain(|model, ids| is_name(model) && !ids.is_empty());
    wanted
}

fn numbers(value: &Value) -> impl Iterator<Item = u64> {
    value
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_u64)
}

/// The name of a record of a list and when it was last written.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
pub struct Named {
    #[serde(rename = "display_name", default, deserialize_with = "or_nothing")]
    pub name: String,
    #[serde(rename = "write_date", default, deserialize_with = "or_nothing")]
    pub written: String,
}

/// Odoo says `false` where there is no text.
fn or_nothing<'de, D: serde::Deserializer<'de>>(value: D) -> Result<String, D::Error> {
    let value = Value::deserialize(value)?;
    Ok(value.as_str().unwrap_or_default().to_owned())
}

/// A record as one account sees it.
#[derive(Clone, Debug, Default)]
pub struct Reading {
    pub fields: Fields,
    /// `None` if it is not there.
    pub values: Option<Map<String, Value>>,
    /// By model and number.
    pub names: BTreeMap<String, BTreeMap<u64, Named>>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Item {
    pub id: u64,
    pub name: String,
    /// The other side has none like it.
    pub alone: bool,
}

/// What a field holds, as a person reads it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Cell {
    /// The account has no such field, or may not see it.
    Missing,
    Empty,
    Flag(bool),
    Text(String),
    /// Of the model in the line. `more` are the ones that do not fit.
    Records {
        items: Vec<Item>,
        more: usize,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Line {
    pub name: String,
    pub label: String,
    pub kind: String,
    pub relation: Option<String>,
    pub left: Cell,
    /// `None` when there is nothing to compare with.
    pub right: Option<Cell>,
    pub differs: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Heading {
    pub name: String,
    pub created: String,
    pub written: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Sheet {
    pub model: String,
    pub id: u64,
    /// `None` if the record is not there.
    pub left: Option<Heading>,
    pub right: Option<Heading>,
    /// Whether both are copies of one record. A number alone does not say so: in two
    /// databases that grew apart, it can be of two records. `None` without both.
    pub same: Option<bool>,
    /// The ones that differ go first.
    pub lines: Vec<Line>,
}

/// Puts a record next to its copy, field by field. Without `right` it only lists the
/// fields of `left`.
pub fn sheet(model: &str, id: u64, left: &Reading, right: Option<&Reading>) -> Sheet {
    let heading = |copy: &Reading| {
        let values = copy.values.as_ref()?;
        let text = |name: &str| values.get(name).and_then(Value::as_str).unwrap_or_default();
        Some(Heading {
            name: text("display_name").to_owned(),
            created: text("create_date").to_owned(),
            written: text("write_date").to_owned(),
        })
    };
    let headings = (heading(left), right.and_then(heading));
    let same = match &headings {
        (Some(left), Some(right)) => Some(left.created == right.created),
        _ => None,
    };
    let names: BTreeSet<&String> = [Some(left), right]
        .into_iter()
        .flatten()
        .filter_map(|copy| copy.values.as_ref())
        .flat_map(Map::keys)
        .filter(|name| !OF_THE_HEADING.contains(&name.as_str()))
        .collect();
    let mut lines: Vec<Line> = names
        .into_iter()
        .filter_map(|name| {
            let field = left.fields.get(name);
            let field = field.or_else(|| right?.fields.get(name))?;
            let (left, right, differs) = match right {
                // A record that is not there differs as a whole, not in each field.
                Some(right) if left.values.is_some() && right.values.is_some() => {
                    let (left, right, differs) = compared(name, left, right);
                    (left, Some(right), differs)
                }
                Some(right) => (cell(name, left), Some(cell(name, right)), false),
                None => (cell(name, left), None, false),
            };
            Some(Line {
                name: name.clone(),
                label: field.label.clone(),
                kind: field.kind.clone(),
                relation: field.relation.clone(),
                left,
                right,
                differs,
            })
        })
        .collect();
    lines.sort_by_cached_key(|line| (!line.differs, line.label.to_lowercase(), line.name.clone()));
    let (left, right) = headings;
    Sheet {
        model: model.to_owned(),
        id,
        left,
        right,
        same,
        lines,
    }
}

fn cell(name: &str, copy: &Reading) -> Cell {
    let value = copy.values.as_ref().and_then(|values| values.get(name));
    let (Some(field), Some(value)) = (copy.fields.get(name), value) else {
        return Cell::Missing;
    };
    let record = |id: u64, name: &str| Item {
        id,
        name: name.to_owned(),
        alone: false,
    };
    match (field.kind.as_str(), value) {
        ("boolean", value) => Cell::Flag(value == &Value::Bool(true)),
        // Everywhere else this is how Odoo says that there is nothing.
        (_, Value::Null | Value::Bool(false)) => Cell::Empty,
        (_, Value::String(text)) if text.is_empty() => Cell::Empty,
        (_, Value::Array(list)) if list.is_empty() => Cell::Empty,
        ("many2one", Value::Array(pair)) => match &pair[..] {
            [id, name, ..] => Cell::Records {
                items: vec![record(
                    id.as_u64().unwrap_or_default(),
                    name.as_str().unwrap_or_default(),
                )],
                more: 0,
            },
            _ => Cell::Text(value.to_string()),
        },
        ("one2many" | "many2many", value) => {
            let names = field.relation.as_ref().and_then(|of| copy.names.get(of));
            let name = |id: u64| {
                let known = names.and_then(|names| names.get(&id));
                known.map_or_else(|| format!("#{id}"), |known| known.name.clone())
            };
            let items = numbers(value).take(MOST_NAMED);
            Cell::Records {
                items: items.map(|id| record(id, &name(id))).collect(),
                more: numbers(value).count().saturating_sub(MOST_NAMED),
            }
        }
        ("selection", value) => {
            let known = field.selection.iter().find(|(one, _)| one == value);
            let value = plain(value);
            Cell::Text(match known {
                Some((_, label)) if *label != value => format!("{label} ({value})"),
                _ => value,
            })
        }
        (_, value) => Cell::Text(plain(value)),
    }
}

fn plain(value: &Value) -> String {
    value
        .as_str()
        .map_or_else(|| value.to_string(), str::to_owned)
}

/// Both cells of a field, and whether they say something else to the person. Their
/// numbers do not count: a tag made twice has the same name and another number.
fn compared(name: &str, left: &Reading, right: &Reading) -> (Cell, Cell, bool) {
    let (mut one, mut other) = (cell(name, left), cell(name, right));
    let is_part = |copy: &Reading| copy.fields.get(name).is_some_and(|f| f.kind == "one2many");
    // The lines of an order are part of it. One with the same number and name can still
    // have another price, and then Odoo wrote it at another moment.
    let parts = is_part(left) && is_part(right);
    let mark = |mine: &Reading, items: &Cell, theirs: &Reading, others: &Cell| -> Vec<bool> {
        let (Cell::Records { items, .. }, others) = (items, others) else {
            return Vec::new();
        };
        let others = match others {
            Cell::Records { items, .. } => &items[..],
            _ => &[],
        };
        let written = |copy: &Reading, id: u64| {
            let relation = copy.fields.get(name)?.relation.as_ref()?;
            Some(copy.names.get(relation)?.get(&id)?.written.clone())
        };
        let same = |one: &Item, other: &Item| {
            one.name == other.name
                && (!parts
                    || (one.id == other.id && written(mine, one.id) == written(theirs, other.id)))
        };
        let alone = |one: &Item| !others.iter().any(|other| same(one, other));
        items.iter().map(alone).collect()
    };
    let marks = (
        mark(left, &one, right, &other),
        mark(right, &other, left, &one),
    );
    for (cell, marks) in [(&mut one, marks.0), (&mut other, marks.1)] {
        if let Cell::Records { items, .. } = cell {
            for (item, alone) in items.iter_mut().zip(marks) {
                item.alone = alone;
            }
        }
    }
    let differs = match (&one, &other) {
        (Cell::Records { items: a, more: x }, Cell::Records { items: b, more: y }) => {
            x != y || a.iter().chain(b).any(|item| item.alone)
        }
        (one, other) => one != other,
    };
    (one, other, differs)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn reads_which_record_a_page_shows() {
        let model = |name: &str, id| Some((Of::Model(name.into()), id));
        let action = |name: &str, id| Some((Of::Action(name.into()), id));
        for (page, expected) in [
            ("/odoo/sales/7", action("sales", 7)),
            ("/odoo/contacts/3/sales/7?debug=1", action("sales", 7)),
            ("/odoo/action-12/7", action("12", 7)),
            (
                "/odoo/action-sale.action_orders/7",
                action("sale.action_orders", 7),
            ),
            // Odoo names the model like this when no action opened the record, and with
            // `m-` in front if the name has no dot.
            ("/odoo/sale.order/7", model("sale.order", 7)),
            ("/odoo/m-x_visit/9", model("x_visit", 9)),
            (
                "/web#id=7&model=sale.order&view_type=form",
                model("sale.order", 7),
            ),
            ("/web?debug=1#model=sale.order&id=7", model("sale.order", 7)),
            // A list, a new record and what is no record.
            ("/odoo/sales", None),
            ("/odoo/7", None),
            ("/odoo/sales/new", None),
            ("/odoo/sales/0", None),
            ("/odoo/3/7", None),
            ("/web#model=sale.order", None),
            ("/web#id=7&model=../../x", None),
            ("/odoo/%2e%2e%2fx/7", None),
            ("/my/orders/7", None),
            ("/", None),
        ] {
            let page = Url::parse(&format!("https://erp.test{page}")).unwrap();
            let found = shown(&page).map(|shown| (shown.of, shown.id));
            assert_eq!(found, expected, "{page}");
        }
    }

    #[test]
    fn knows_what_must_not_be_read() {
        for name in [
            "access_token",
            "Password",
            "new_password",
            "signup_token",
            "stripe_secret_key",
        ] {
            assert!(is_secret(name), "{name}");
        }
        for name in ["name", "pass_count", "amount_total", "x_studio_key"] {
            assert!(!is_secret(name), "{name}");
        }
    }

    fn fields() -> Fields {
        serde_json::from_value(json!({
            "id": { "type": "integer", "string": "ID", "store": true },
            "display_name": { "type": "char", "string": "Display Name" },
            "create_date": { "type": "datetime", "string": "Created on", "store": true },
            "write_date": { "type": "datetime", "string": "Last Updated on", "store": true },
            "name": { "type": "char", "string": "Reference", "store": true },
            "note": { "type": "text", "string": "Note", "store": true },
            "locked": { "type": "boolean", "string": "Locked", "store": true },
            "amount": { "type": "monetary", "string": "Total", "store": true },
            "state": { "type": "selection", "string": "Status", "store": true,
                       "selection": [["draft", "Quotation"], ["sale", "Sales Order"]] },
            "partner_id": { "type": "many2one", "string": "Customer", "store": true, "relation": "res.partner" },
            "tag_ids": { "type": "many2many", "string": "Tags", "store": true, "relation": "crm.tag" },
            "order_line": { "type": "one2many", "string": "Lines", "store": true, "relation": "sale.order.line" },
            "message_ids": { "type": "one2many", "string": "Messages", "store": true, "relation": "mail.message" },
            "access_token": { "type": "char", "string": "Token", "store": true },
            "image": { "type": "binary", "string": "Image", "store": true },
            "barcode": { "type": "char", "string": "Barcode", "company_dependent": true },
            "margin": { "type": "float", "string": "Margin" },
            "country_code": { "type": "char", "string": "Country", "related": "partner_id.code" },
            "list_price": { "type": "float", "string": "Price", "related": "template_id.list_price" }
        }))
        .unwrap()
    }

    fn order() -> Value {
        json!({
            "id": 7, "display_name": "S00007", "create_date": "2026-01-02 10:00:00",
            "write_date": "2026-01-03 10:00:00", "name": "S00007", "note": false, "locked": false,
            "amount": 120.5, "state": "sale", "partner_id": [3, "Azure"], "tag_ids": [1, 2],
            "order_line": [10, 11], "barcode": ""
        })
    }

    fn copy(values: Value, tags: Value, lines: Value) -> Reading {
        let names = json!({ "crm.tag": tags, "sale.order.line": lines });
        Reading {
            fields: fields(),
            values: values.as_object().cloned(),
            names: serde_json::from_value(names).unwrap(),
        }
    }

    fn tags() -> Value {
        json!({ "1": { "display_name": "New" }, "2": { "display_name": "Big" } })
    }

    fn lines() -> Value {
        json!({ "10": { "display_name": "Desk", "write_date": "2026-01-02 10:00:00" },
                "11": { "display_name": "Lamp", "write_date": "2026-01-02 10:00:00" } })
    }

    fn differing(sheet: &Sheet) -> Vec<&str> {
        let lines = sheet.lines.iter().filter(|line| line.differs);
        lines.map(|line| line.name.as_str()).collect()
    }

    #[test]
    fn reads_what_the_database_keeps_and_nothing_secret() {
        let read = to_read(&fields());
        assert_eq!(read[..3], ["display_name", "create_date", "write_date"]);
        let rest = [
            "amount",
            "barcode",
            "list_price",
            "locked",
            "name",
            "note",
            "order_line",
            "partner_id",
            "state",
            "tag_ids",
        ];
        assert_eq!(read[3..], rest);
        let wanted = to_name(&fields(), order().as_object().unwrap());
        let wanted: Vec<_> = wanted
            .into_iter()
            .map(|(model, ids)| (model, ids.len()))
            .collect();
        assert_eq!(
            wanted,
            [("crm.tag".into(), 2), ("sale.order.line".into(), 2)]
        );
    }

    #[test]
    fn shows_the_fields_of_a_record() {
        let sheet = sheet("sale.order", 7, &copy(order(), tags(), lines()), None);
        assert_eq!(sheet.left.as_ref().unwrap().name, "S00007");
        assert_eq!((sheet.same, differing(&sheet).len()), (None, 0));
        let shown = |name: &str| {
            let line = sheet.lines.iter().find(|line| line.name == name).unwrap();
            assert_eq!(line.right, None);
            line.left.clone()
        };
        assert_eq!(shown("note"), Cell::Empty);
        assert_eq!(shown("barcode"), Cell::Empty);
        assert_eq!(shown("locked"), Cell::Flag(false));
        assert_eq!(shown("amount"), Cell::Text("120.5".into()));
        assert_eq!(shown("state"), Cell::Text("Sales Order (sale)".into()));
        let one = |id, name: &str| Item {
            id,
            name: name.into(),
            alone: false,
        };
        let customer = Cell::Records {
            items: vec![one(3, "Azure")],
            more: 0,
        };
        assert_eq!(shown("partner_id"), customer);
        let tags = Cell::Records {
            items: vec![one(1, "New"), one(2, "Big")],
            more: 0,
        };
        assert_eq!(shown("tag_ids"), tags);
        // In the order of their labels, without what goes in the heading.
        let labels: Vec<_> = sheet.lines.iter().map(|line| line.label.as_str()).collect();
        assert!(labels.is_sorted(), "{labels:?}");
        assert!(!labels.contains(&"Created on"));
    }

    #[test]
    fn a_copy_differs_only_where_someone_changed_it() {
        let left = copy(order(), tags(), lines());
        let same = sheet("sale.order", 7, &left, Some(&left));
        assert_eq!((same.same, differing(&same).len()), (Some(true), 0));

        let mut changed = order();
        for (name, value) in [
            ("write_date", json!("2026-02-01 08:00:00")),
            ("amount", json!(99)),
            ("state", json!("draft")),
            ("note", json!("call first")),
            // The same tag made again, with another number.
            ("tag_ids", json!([1, 8])),
        ] {
            changed[name] = value;
        }
        let tags = json!({ "1": { "display_name": "New" }, "8": { "display_name": "Big" } });
        let mut other_lines = lines();
        other_lines["11"]["write_date"] = json!("2026-02-01 08:00:00");
        let right = copy(changed, tags, other_lines);
        let sheet = sheet("sale.order", 7, &left, Some(&right));
        assert_eq!(sheet.same, Some(true));
        assert_eq!(differing(&sheet), ["order_line", "note", "state", "amount"]);
        assert!(sheet.lines[4..].iter().all(|line| !line.differs));
        // The line says which part of the order changed.
        let Cell::Records { items, .. } = &sheet.lines[0].left else {
            panic!("no records");
        };
        let alone: Vec<_> = items.iter().map(|item| (item.id, item.alone)).collect();
        assert_eq!(alone, [(10, false), (11, true)]);
    }

    #[test]
    fn says_when_it_is_another_record_or_none() {
        let left = copy(order(), tags(), lines());
        let mut other = order();
        other["create_date"] = json!("2026-05-05 05:05:05");
        let found = sheet("sale.order", 7, &left, Some(&copy(other, tags(), lines())));
        assert_eq!(found.same, Some(false));

        let nothing = Reading {
            values: None,
            ..left.clone()
        };
        let found = sheet("sale.order", 7, &left, Some(&nothing));
        assert_eq!((found.same, found.right.is_none()), (None, true));
        assert!(differing(&found).is_empty());
        assert_eq!(found.lines[0].right, Some(Cell::Missing));
    }

    #[test]
    fn says_when_only_one_has_the_field() {
        let left = copy(order(), tags(), lines());
        let mut right = left.clone();
        right.fields.remove("note");
        if let Some(values) = &mut right.values {
            values.remove("note");
        }
        let sheet = sheet("sale.order", 7, &left, Some(&right));
        // Nothing written there, but the field itself is missing.
        assert_eq!(differing(&sheet), ["note"]);
        assert_eq!(sheet.lines[0].right, Some(Cell::Missing));
    }

    #[test]
    fn a_long_list_says_how_many_do_not_fit() {
        let mut many = order();
        many["tag_ids"] = (1..=60).collect();
        let left = copy(many.clone(), tags(), lines());
        many["tag_ids"] = (1..=61).collect();
        let sheet = sheet("sale.order", 7, &left, Some(&copy(many, tags(), lines())));
        assert_eq!(differing(&sheet), ["tag_ids"]);
        let Cell::Records { items, more } = &sheet.lines[0].left else {
            panic!("no records");
        };
        assert_eq!((items.len(), *more), (MOST_NAMED, 10));
        assert_eq!(items[2].name, "#3");
    }
}

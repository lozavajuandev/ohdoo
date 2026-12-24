use std::{collections::BTreeSet, fmt, net::IpAddr, str::FromStr};

use serde::{Deserialize, Serialize};
use url::{Host, Url};
use uuid::Uuid;

use crate::Zoom;

/// Identifies one account on one server. It also names the browsing profile, so
/// two instances never share cookies even when they point at the same address.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct InstanceId(Uuid);

impl InstanceId {
    pub fn random() -> Self {
        Self(Uuid::new_v4())
    }

    pub fn from_bytes(bytes: [u8; 16]) -> Self {
        Self(Uuid::from_bytes(bytes))
    }

    pub fn as_bytes(&self) -> [u8; 16] {
        *self.0.as_bytes()
    }
}

impl fmt::Display for InstanceId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0.simple())
    }
}

impl FromStr for InstanceId {
    type Err = uuid::Error;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        text.parse().map(Self)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Instance {
    pub id: InstanceId,
    pub name: String,
    /// Scheme, host and port only. Built by [`parse_address`].
    pub address: Url,
    /// Extra hosts a tab may visit, for single sign-on providers.
    #[serde(default)]
    pub sign_in_hosts: BTreeSet<String>,
    #[serde(default)]
    pub zoom: Zoom,
    /// Which of the [`COLORS`] tells its tabs apart. Earlier versions did not
    /// write one; [`give_colors`] does.
    #[serde(default)]
    pub color: Option<u8>,
    #[serde(default)]
    pub kind: Kind,
    /// Whether AI agents may read it. Nobody's business until the person says so.
    #[serde(default)]
    pub agents: bool,
}

/// What a mistake costs there. Each kind but the first one shows in its pages.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    #[default]
    Unmarked,
    /// The real company.
    Production,
    /// A copy to practice on.
    Test,
}

/// How many colors the interface has.
pub const COLORS: u8 = 6;

/// What the person can change of an instance. Not its address: the session of
/// one server is of no use in another.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct Changes {
    pub name: String,
    pub color: u8,
    pub kind: Kind,
    /// As the person writes them; see [`parse_hosts`].
    pub sign_in_hosts: String,
    pub agents: bool,
}

impl Instance {
    pub fn new(name: &str, address: Url) -> Self {
        Self {
            id: InstanceId::random(),
            name: name_or_host(name, &address),
            address,
            // Databases on Odoo Online offer "Sign in with Odoo.com".
            sign_in_hosts: BTreeSet::from(["accounts.odoo.com".to_owned()]),
            zoom: Zoom::default(),
            color: None,
            kind: Kind::default(),
            agents: false,
        }
    }

    /// All of the changes or, with an error, none.
    pub fn change(&mut self, changes: &Changes) -> Result<(), AddressError> {
        self.sign_in_hosts = parse_hosts(&changes.sign_in_hosts)?;
        self.name = name_or_host(&changes.name, &self.address);
        self.color = Some(changes.color % COLORS);
        self.kind = changes.kind;
        self.agents = changes.agents;
        Ok(())
    }

    /// The address of a page of another instance in this one. The path says which
    /// record it is, so it is the same record only if one is a copy of the other.
    /// Of the rest it keeps what Odoo uses to choose a screen: there could also be
    /// a token, and that one is for the other server.
    pub fn counterpart(&self, page: &Url) -> Url {
        let mut address = self.address.clone();
        address.set_path(page.path());
        address.set_query(only_screen(page.query()).as_deref());
        address.set_fragment(only_screen(page.fragment()).as_deref());
        address
    }

    pub fn owns(&self, url: &Url) -> bool {
        // `origin()` of a blob URL is the origin of the page that created it.
        url.origin().is_tuple() && url.origin() == self.address.origin()
    }
}

/// Where a new tab opens without asking: the only instance, if there is one.
/// With two or more, even two people on one database, the person chooses.
pub fn for_new_tab(instances: &[Instance]) -> Option<&Instance> {
    match instances {
        [only] => Some(only),
        _ => None,
    }
}

/// Up to Odoo 17 the screen is in the fragment: `#model=sale.order&id=7`.
fn only_screen(pairs: Option<&str>) -> Option<String> {
    const SCREEN: [&str; 6] = ["action", "active_id", "id", "menu_id", "model", "view_type"];
    let pairs = pairs.unwrap_or_default().split('&');
    let kept = pairs.filter(|pair| {
        let name = pair.split_once('=').map(|(name, _)| name);
        name.is_some_and(|name| SCREEN.contains(&name))
    });
    let kept: Vec<&str> = kept.collect();
    (!kept.is_empty()).then(|| kept.join("&"))
}

fn name_or_host(name: &str, address: &Url) -> String {
    match name.trim() {
        "" => address.host_str().unwrap_or_default().to_owned(),
        name => name.to_owned(),
    }
}

/// Gives a color to the instances that have none: the least used one. In a list
/// of an earlier version, that is the one they already showed.
pub fn give_colors(instances: &mut [Instance]) {
    for at in 0..instances.len() {
        if instances[at].color.is_none() {
            let uses = |color: &u8| {
                let same = instances.iter().filter(|one| one.color == Some(*color));
                same.count()
            };
            instances[at].color = (0..COLORS).min_by_key(uses);
        }
    }
}

/// Moves an instance to a position, counted without the instance itself.
pub fn move_instance(instances: &mut Vec<Instance>, id: InstanceId, position: usize) {
    if let Some(from) = instances.iter().position(|one| one.id == id) {
        let instance = instances.remove(from);
        instances.insert(position.min(instances.len()), instance);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AddressError {
    Empty,
    Invalid,
    /// Plain HTTP would send the password and the session cookie unencrypted.
    InsecureHttp,
    /// `https://user:password@host` would store a password in our settings.
    HasCredentials,
    /// A sign-in site that is not the name of one site.
    InvalidHost,
}

/// Reads the sites where a tab may go to sign in, apart by commas or spaces.
/// Someone may paste a whole address; only its host counts. There are no
/// wildcards: `*.example.com` could let in a page that anyone can publish.
pub fn parse_hosts(input: &str) -> Result<BTreeSet<String>, AddressError> {
    let written = input.split([',', ';']).flat_map(str::split_whitespace);
    written
        .map(|one| {
            let url = parse_address(one).map_err(|error| match error {
                AddressError::Invalid => AddressError::InvalidHost,
                other => other,
            })?;
            match url.host() {
                // A port would be forgotten, and then never match.
                Some(Host::Domain(name))
                    if name.contains('.') && !name.contains('*') && url.port().is_none() =>
                {
                    Ok(name.to_owned())
                }
                _ => Err(AddressError::InvalidHost),
            }
        })
        .collect()
}

/// Turns what a person types (`company.odoo.com`, a link copied from the
/// browser) into the address of an instance.
pub fn parse_address(input: &str) -> Result<Url, AddressError> {
    let input = input.trim();
    if input.is_empty() {
        return Err(AddressError::Empty);
    }
    let parsed = if input.contains("://") {
        Url::parse(input)
    } else {
        let guess = Url::parse(&format!("https://{input}"));
        match guess {
            Ok(url) if is_loopback(&url) => Url::parse(&format!("http://{input}")),
            other => other,
        }
    };
    let mut url = parsed.map_err(|_| AddressError::Invalid)?;

    if !matches!(url.scheme(), "http" | "https") || url.host().is_none() {
        return Err(AddressError::Invalid);
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err(AddressError::HasCredentials);
    }
    if url.scheme() == "http" && !is_loopback(&url) {
        return Err(AddressError::InsecureHttp);
    }
    url.set_path("/");
    url.set_query(None);
    url.set_fragment(None);
    Ok(url)
}

fn is_loopback(url: &Url) -> bool {
    match url.host() {
        Some(Host::Domain(name)) => name == "localhost" || name.ends_with(".localhost"),
        Some(Host::Ipv4(ip)) => IpAddr::V4(ip).is_loopback(),
        Some(Host::Ipv6(ip)) => IpAddr::V6(ip).is_loopback(),
        None => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ok(input: &str) -> String {
        parse_address(input).unwrap().to_string()
    }

    #[test]
    fn accepts_what_people_paste() {
        assert_eq!(ok(" company.odoo.com "), "https://company.odoo.com/");
        assert_eq!(
            ok("https://erp.example.com/odoo/action-12?debug=1#x"),
            "https://erp.example.com/"
        );
        assert_eq!(ok("erp.example.com:8443"), "https://erp.example.com:8443/");
        assert_eq!(ok("localhost:8069"), "http://localhost:8069/");
        assert_eq!(ok("http://127.0.0.1:8069/web"), "http://127.0.0.1:8069/");
    }

    #[test]
    fn refuses_unsafe_addresses() {
        let cases = [
            ("", AddressError::Empty),
            ("http://erp.example.com", AddressError::InsecureHttp),
            ("http://localhost.example.com", AddressError::InsecureHttp),
            ("http://192.168.1.10:8069", AddressError::InsecureHttp),
            ("https://u:p@erp.example.com", AddressError::HasCredentials),
            ("file:///etc/passwd", AddressError::Invalid),
            ("javascript:alert(1)", AddressError::Invalid),
            ("not an address", AddressError::Invalid),
        ];
        for (input, error) in cases {
            assert_eq!(parse_address(input), Err(error), "{input}");
        }
    }

    #[test]
    fn reads_the_file_of_an_earlier_version() {
        let written = r#"{ "id": "0b1c7a3e-5d2f-4a7c-9c1e-2f6d8b4a9e10", "name": "Sales",
                           "address": "https://erp.example.com/" }"#;
        let instance: Instance = serde_json::from_str(written).unwrap();
        assert_eq!(instance.zoom, Zoom::default());
        assert_eq!(instance.kind, Kind::Unmarked);
    }

    fn several(count: usize) -> Vec<Instance> {
        let address = parse_address("erp.example.com").unwrap();
        let one = |i| Instance::new(&format!("{i}"), address.clone());
        (0..count).map(one).collect()
    }

    fn colors(instances: &[Instance]) -> Vec<u8> {
        instances.iter().filter_map(|one| one.color).collect()
    }

    #[test]
    fn an_instance_keeps_its_color_when_another_one_goes() {
        let mut instances = several(8);
        give_colors(&mut instances);
        // As earlier versions did, by position.
        assert_eq!(colors(&instances), [0, 1, 2, 3, 4, 5, 0, 1]);
        instances.remove(1);
        give_colors(&mut instances);
        assert_eq!(colors(&instances), [0, 2, 3, 4, 5, 0, 1]);
        // A new one takes the color that is used the least.
        instances.retain(|one| one.color != Some(3));
        instances.extend(several(1));
        give_colors(&mut instances);
        assert_eq!(instances.last().unwrap().color, Some(3));
    }

    #[test]
    fn changes_the_name_the_color_and_the_kind() {
        let mut instance = several(1).remove(0);
        let before = instance.clone();
        let changes = |name: &str, color| Changes {
            name: name.into(),
            color,
            kind: Kind::Production,
            sign_in_hosts: "accounts.odoo.com".into(),
            agents: true,
        };
        assert!(!instance.agents);
        instance.change(&changes("  Sales  ", 4)).unwrap();
        assert_eq!((instance.name.as_str(), instance.color), ("Sales", Some(4)));
        assert_eq!(instance.kind, Kind::Production);
        assert!(instance.agents);
        instance.change(&changes(" ", 250)).unwrap();
        assert_eq!(instance.name, "erp.example.com");
        assert!(instance.color < Some(COLORS));
        // The profile, and with it the session, stays.
        assert_eq!(
            (instance.id, &instance.address),
            (before.id, &before.address)
        );

        let wrong = Changes {
            sign_in_hosts: "*.example.com".into(),
            ..changes("Other", 1)
        };
        let kept = instance.clone();
        assert_eq!(instance.change(&wrong), Err(AddressError::InvalidHost));
        assert_eq!(instance, kept);
    }

    #[test]
    fn finds_the_same_page_in_another_instance() {
        let copy = Instance::new("Test", parse_address("test.example.com:8443").unwrap());
        for (page, expected) in [
            ("/odoo/sales/7", "/odoo/sales/7"),
            ("/odoo/action-12/7?debug=1", "/odoo/action-12/7"),
            (
                "/web?debug=assets#cids=1&id=7&menu_id=3&model=sale.order&view_type=form",
                "/web#id=7&menu_id=3&model=sale.order&view_type=form",
            ),
            ("/my/orders/7?access_token=secret&id=7", "/my/orders/7?id=7"),
            (
                "/web/reset_password?token=secret#secret",
                "/web/reset_password",
            ),
        ] {
            let page = Url::parse(&format!("https://erp.example.com{page}")).unwrap();
            let found = copy.counterpart(&page);
            assert_eq!(
                found.as_str(),
                format!("https://test.example.com:8443{expected}")
            );
            assert!(copy.owns(&found));
        }
    }

    #[test]
    fn reads_the_sites_to_sign_in() {
        let hosts = |input: &str| {
            parse_hosts(input).map(|hosts| hosts.into_iter().collect::<Vec<_>>().join(" "))
        };
        for (input, expected) in [
            ("", ""),
            ("Login.MicrosoftOnline.com", "login.microsoftonline.com"),
            ("b.test, a.test;c.test\n a.test", "a.test b.test c.test"),
            ("https://company.okta.com/app/x?y=1#z", "company.okta.com"),
        ] {
            assert_eq!(hosts(input).as_deref(), Ok(expected), "{input}");
        }
        for (input, error) in [
            ("*.okta.com", AddressError::InvalidHost),
            ("okta", AddressError::InvalidHost),
            ("localhost", AddressError::InvalidHost),
            ("192.168.1.10", AddressError::InvalidHost),
            ("login.test:8443", AddressError::InvalidHost),
            ("good.test, <script>", AddressError::InvalidHost),
            ("http://login.test", AddressError::InsecureHttp),
            ("https://me:secret@login.test", AddressError::HasCredentials),
        ] {
            assert_eq!(hosts(input), Err(error), "{input}");
        }
    }

    #[test]
    fn moves_an_instance_within_the_list() {
        let mut instances = several(3);
        let ids: Vec<_> = instances.iter().map(|one| one.id).collect();
        let order = |instances: &[Instance]| -> Vec<_> {
            let places = instances
                .iter()
                .map(|one| ids.iter().position(|id| *id == one.id));
            places.flatten().collect()
        };
        move_instance(&mut instances, ids[2], 0);
        assert_eq!(order(&instances), [2, 0, 1]);
        move_instance(&mut instances, ids[2], 99);
        assert_eq!(order(&instances), [0, 1, 2]);
        move_instance(&mut instances, InstanceId::random(), 0);
        assert_eq!(order(&instances), [0, 1, 2]);
    }

    #[test]
    fn same_address_twice_gives_two_profiles() {
        let address = parse_address("erp.example.com").unwrap();
        let a = Instance::new("Sales", address.clone());
        let b = Instance::new("", address);
        assert_ne!(a.id.as_bytes(), b.id.as_bytes());
        assert_eq!(b.name, "erp.example.com");
    }

    #[test]
    fn a_new_tab_asks_only_when_there_is_a_choice() {
        let instance = |name, address| Instance::new(name, parse_address(address).unwrap());
        assert_eq!(for_new_tab(&[]), None);
        let only = [instance("Sales", "erp.example.com")];
        assert_eq!(for_new_tab(&only), Some(&only[0]));
        // Two people on one database, and two databases: the person chooses.
        let four = [
            instance("Ana", "erp.example.com"),
            instance("Luis", "erp.example.com"),
            instance("Test", "test.example.com"),
            instance("Demo", "demo.odoo.com"),
        ];
        assert_eq!(for_new_tab(&four[..2]), None);
        assert_eq!(for_new_tab(&four), None);
    }

    #[test]
    fn survives_a_round_trip_to_disk() {
        let instance = Instance::new("A", parse_address("erp.example.com").unwrap());
        let json = serde_json::to_string(&instance).unwrap();
        assert_eq!(serde_json::from_str::<Instance>(&json).unwrap(), instance);
    }
}

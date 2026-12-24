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
}

impl Instance {
    pub fn new(name: &str, address: Url) -> Self {
        let name = match name.trim() {
            "" => address.host_str().unwrap_or_default().to_owned(),
            name => name.to_owned(),
        };
        Self {
            id: InstanceId::random(),
            name,
            address,
            // Databases on Odoo Online offer "Sign in with Odoo.com".
            sign_in_hosts: BTreeSet::from(["accounts.odoo.com".to_owned()]),
            zoom: Zoom::default(),
        }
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

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AddressError {
    Empty,
    Invalid,
    /// Plain HTTP would send the password and the session cookie unencrypted.
    InsecureHttp,
    /// `https://user:password@host` would store a password in our settings.
    HasCredentials,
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

use serde::{Deserialize, Serialize};
use url::Url;

use crate::{Instance, InstanceId, debug::without_mode};

/// A page to come back to, in the instance where it was.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Favorite {
    pub instance: InstanceId,
    pub title: String,
    pub url: Url,
}

impl Favorite {
    pub fn is(&self, instance: InstanceId, page: &Url) -> bool {
        self.instance == instance && self.url == without_mode(page)
    }
}

/// In the order in which the person added them.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Favorites(Vec<Favorite>);

impl Favorites {
    pub fn list(&self) -> &[Favorite] {
        &self.0
    }

    /// Adds a page, or takes it out if it was there.
    pub fn toggle(&mut self, instance: InstanceId, title: &str, page: &Url) {
        let before = self.0.len();
        self.0.retain(|one| !one.is(instance, page));
        if self.0.len() == before {
            self.0.push(Favorite {
                instance,
                title: title.to_owned(),
                url: without_mode(page),
            });
        }
    }

    pub fn remove(&mut self, place: usize) {
        if place < self.0.len() {
            self.0.remove(place);
        }
    }

    /// Keeps only the pages of these instances. The file can be edited.
    pub fn keep(&mut self, instances: &[Instance]) {
        self.0.retain(|favorite| {
            let mut instances = instances.iter();
            instances.any(|one| one.id == favorite.instance && one.owns(&favorite.url))
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parse_address;

    #[test]
    fn a_page_is_a_favorite_once_in_each_instance() {
        let address = parse_address("erp.example.com").unwrap();
        let [one, two] = ["1", "2"].map(|name| Instance::new(name, address.clone()));
        let page = |path: &str| address.join(path).unwrap();
        let mut favorites = Favorites::default();
        favorites.toggle(one.id, "Sales", &page("/odoo/sales?debug=1"));
        favorites.toggle(two.id, "Sales", &page("/odoo/sales"));
        favorites.toggle(one.id, "Contacts", &page("/odoo/contacts"));
        assert_eq!(favorites.list().len(), 3);
        assert_eq!(favorites.list()[0].url, page("/odoo/sales"));
        // The developer mode does not make it another page.
        assert!(favorites.list()[0].is(one.id, &page("/odoo/sales?debug=assets")));
        favorites.toggle(one.id, "Sales", &page("/odoo/sales"));
        let left: Vec<_> = favorites.list().iter().map(|one| one.instance).collect();
        assert_eq!(left, [two.id, one.id]);
        favorites.remove(9);
        favorites.remove(1);
        assert_eq!(favorites.list().len(), 1);
    }

    #[test]
    fn forgets_what_is_of_no_instance() {
        let one = Instance::new("1", parse_address("erp.example.com").unwrap());
        let mut favorites = Favorites::default();
        favorites.toggle(one.id, "Sales", &one.address.join("/odoo/sales").unwrap());
        favorites.toggle(one.id, "Other", &Url::parse("https://evil.test/").unwrap());
        favorites.toggle(InstanceId::random(), "Gone", &one.address);
        favorites.keep(std::slice::from_ref(&one));
        assert_eq!(favorites.list().len(), 1);
        favorites.keep(&[]);
        assert_eq!(favorites, Favorites::default());
    }
}

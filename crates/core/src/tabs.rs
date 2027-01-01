use std::{
    cmp::Reverse,
    collections::{BTreeMap, BTreeSet, HashMap},
    time::{Duration, Instant},
};

use serde::{Deserialize, Serialize};
use url::Url;

use crate::{DeveloperMode, Instance, InstanceId, debug::without_mode};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct TabId(u32);

impl std::fmt::Display for TabId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.fmt(f)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Tab {
    pub id: TabId,
    pub instance: InstanceId,
    pub title: String,
    pub url: Url,
    /// Only the address and the title are left; the page loads when needed.
    pub asleep: bool,
    /// Nothing until its page says so, or when that page is not of Odoo.
    pub developer_mode: Option<DeveloperMode>,
    /// Pinned tabs go first, and only leave when the person closes them one by one.
    pub pinned: bool,
    /// Set while its page takes too much memory: how much, in tenths of a
    /// gigabyte, which is as fine as the tab says it.
    pub heavy: Option<u32>,
    /// Counts the pages this tab has had, so that a new one never takes the
    /// name of one that is still closing.
    #[serde(skip)]
    pub page: u32,
    /// When it stopped being the active tab.
    #[serde(skip)]
    left: Instant,
}

impl Tab {
    fn saved(&self) -> SavedTab {
        SavedTab {
            instance: self.instance,
            title: plain_title(&self.title).to_owned(),
            url: without_mode(&self.url),
            pinned: self.pinned,
        }
    }
}

/// Whether the person can send a tab to sleep.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rest {
    /// Yes. If it is the active one, first this other tab takes its place.
    Free(Option<TabId>),
    Asleep,
    /// It is the only tab, so no other one can take its place in front.
    Alone,
}

/// What may keep a tab awake when something sends it to sleep.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Keeps {
    /// That it shows in the window, or that its page is light and the only one of
    /// its instance: the watcher that would receive its messages takes a good part
    /// of what it frees, and the tab would have to load again. For the tabs that
    /// only time sends to sleep.
    SightOrInstance,
    /// Only that it shows in the window. The person asked, or the pages take too
    /// much memory.
    Sight,
    /// Nothing: nobody can see the window, so nobody looks at the tabs in it.
    Nothing,
}

/// Odoo puts the number of unread messages before the title: "(3) Sales".
fn count(title: &str) -> Option<(u32, &str)> {
    let (count, rest) = title.strip_prefix('(')?.split_once(") ")?;
    Some((count.parse().ok()?, rest))
}

/// A title without that number.
pub fn plain_title(title: &str) -> &str {
    count(title).map_or(title, |(_, rest)| rest)
}

/// A weight in bytes as a tab says it: in tenths of a gigabyte.
fn tenths(bytes: u64) -> u32 {
    const TENTH: u64 = (1 << 30) / 10;
    let tenths = bytes.saturating_add(TENTH / 2) / TENTH;
    u32::try_from(tenths).unwrap_or(u32::MAX)
}

/// The open tabs as they are kept on disk.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Session {
    pub tabs: Vec<SavedTab>,
    pub active: usize,
    /// The places of the two that were side by side.
    #[serde(default)]
    pub pair: Option<(usize, usize)>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedTab {
    pub instance: InstanceId,
    pub title: String,
    pub url: Url,
    #[serde(default)]
    pub pinned: bool,
}

const REMEMBERED_CLOSED_TABS: usize = 20;

/// The order of the tabs and which one is in front.
#[derive(Debug, Default)]
pub struct Tabs {
    list: Vec<Tab>,
    active: Option<TabId>,
    /// Two tabs that show side by side whenever one of them is active, the one on
    /// the left first.
    pair: Option<(TabId, TabId)>,
    closed: Vec<SavedTab>,
    last_id: u32,
}

impl Tabs {
    pub fn list(&self) -> &[Tab] {
        &self.list
    }

    pub fn active(&self) -> Option<TabId> {
        self.active
    }

    /// The tabs whose page shows, from left to right.
    pub fn in_sight(&self) -> Vec<TabId> {
        match (self.active, self.pair) {
            (Some(active), Some((left, right))) if active == left || active == right => {
                vec![left, right]
            }
            (active, _) => active.into_iter().collect(),
        }
    }

    pub fn is_paired(&self, id: TabId) -> bool {
        self.pair
            .is_some_and(|(left, right)| id == left || id == right)
    }

    /// Shows a tab on the right of the active one. There is one pair at a time.
    pub fn pair_with_active(&mut self, id: TabId) {
        if let Some(active) = self.active.filter(|active| *active != id)
            && self.position(id).is_some()
        {
            self.pair = Some((active, id));
        }
    }

    pub fn separate(&mut self) {
        // The one that goes out of sight has just been looked at.
        for id in self.in_sight() {
            if let Some(tab) = self.get_mut(id) {
                tab.left = Instant::now();
            }
        }
        self.pair = None;
    }

    pub fn get(&self, id: TabId) -> Option<&Tab> {
        self.list.iter().find(|tab| tab.id == id)
    }

    pub fn get_mut(&mut self, id: TabId) -> Option<&mut Tab> {
        self.list.iter_mut().find(|tab| tab.id == id)
    }

    /// Opens a tab next to the active one and brings it to the front.
    pub fn open(&mut self, instance: InstanceId, url: Url) -> TabId {
        let at = self
            .active
            .and_then(|active| self.position(active))
            .map_or(self.list.len(), |i| i + 1)
            .max(self.pinned());
        let mut tab = self.create(instance, url);
        tab.asleep = false;
        let id = tab.id;
        self.list.insert(at, tab);
        self.activate(id);
        id
    }

    fn create(&mut self, instance: InstanceId, url: Url) -> Tab {
        self.last_id += 1;
        Tab {
            id: TabId(self.last_id),
            instance,
            title: String::new(),
            url,
            asleep: true,
            developer_mode: None,
            pinned: false,
            heavy: None,
            page: 0,
            left: Instant::now(),
        }
    }

    pub fn session(&self) -> Session {
        let active = self.active.and_then(|active| self.position(active));
        Session {
            tabs: self.list.iter().map(Tab::saved).collect(),
            active: active.unwrap_or_default(),
            pair: self
                .pair
                .and_then(|(left, right)| Some((self.position(left)?, self.position(right)?))),
        }
    }

    /// Adds the tabs of an earlier run, all asleep. Skips the ones whose instance
    /// is gone or whose address is not part of it, since the file can be edited.
    /// A tab that is already open, from a link that started the app, stays active.
    pub fn restore(&mut self, session: Session, instances: &[Instance]) {
        let busy = self.active.is_some();
        let mut restored = BTreeMap::new();
        for (position, saved) in session.tabs.into_iter().enumerate() {
            let known = instances
                .iter()
                .any(|instance| instance.id == saved.instance && instance.owns(&saved.url));
            if !known || saved.url.scheme() == "blob" {
                continue;
            }
            let mut tab = self.create(saved.instance, saved.url);
            tab.title = saved.title;
            tab.pinned = saved.pinned;
            restored.insert(position, tab.id);
            if self.active.is_none() || (position == session.active && !busy) {
                self.active = Some(tab.id);
            }
            let at = if tab.pinned {
                self.pinned()
            } else {
                self.list.len()
            };
            self.list.insert(at, tab);
        }
        self.pair = session.pair.and_then(|(left, right)| {
            let pair = (*restored.get(&left)?, *restored.get(&right)?);
            (pair.0 != pair.1).then_some(pair)
        });
    }

    /// How many pinned tabs there are, which is also where the rest begin.
    fn pinned(&self) -> usize {
        self.list.iter().filter(|tab| tab.pinned).count()
    }

    /// Puts a tab at the end of the pinned ones, or right after them.
    pub fn pin(&mut self, id: TabId, pinned: bool) {
        if let Some(from) = self.position(id) {
            let mut tab = self.list.remove(from);
            tab.pinned = pinned;
            self.list.insert(self.pinned(), tab);
        }
    }

    /// The tabs that go when the person closes all the others, or only the ones
    /// `after` this one.
    pub fn closable(&self, id: TabId, after: bool) -> Vec<TabId> {
        let Some(at) = self.position(id) else {
            return Vec::new();
        };
        let tabs = self.list.iter().enumerate();
        tabs.filter(|(i, tab)| !tab.pinned && if after { *i > at } else { *i != at })
            .map(|(_, tab)| tab.id)
            .collect()
    }

    /// Unlike [`Tabs::sleep`], it also answers for the active tab.
    pub fn rest(&self, id: TabId) -> Rest {
        if self.get(id).is_none_or(|tab| tab.asleep) {
            return Rest::Asleep;
        }
        if self.active != Some(id) {
            return Rest::Free(None);
        }
        // Better one that does not have to load.
        let others = || self.recent().into_iter().filter(|other| *other != id);
        let awake = |other: &TabId| self.get(*other).is_some_and(|tab| !tab.asleep);
        match others().find(awake).or_else(|| others().next()) {
            Some(next) => Rest::Free(Some(next)),
            None => Rest::Alone,
        }
    }

    /// Returns false when the tab was already awake or does not exist.
    pub fn wake(&mut self, id: TabId) -> bool {
        match self.get_mut(id) {
            Some(tab) if tab.asleep => {
                tab.asleep = false;
                tab.page += 1;
                tab.left = Instant::now();
                true
            }
            _ => false,
        }
    }

    /// Puts a tab to sleep, unless something `keeps` it awake: it may have come into
    /// sight or become needed in the meantime.
    pub fn sleep(&mut self, id: TabId, keeps: Keeps) -> Option<Tab> {
        if !self.can_sleep(id, keeps) {
            return None;
        }
        let tab = self.get_mut(id)?;
        tab.asleep = true;
        // Nobody will keep the number up to date.
        tab.title = plain_title(&tab.title).to_owned();
        tab.url = without_mode(&tab.url);
        tab.developer_mode = None;
        tab.heavy = None;
        Some(tab.clone())
    }

    /// Whether a tab has a page that may go, with what `keeps` it here.
    fn can_sleep(&self, id: TabId, keeps: Keeps) -> bool {
        let Some(tab) = self.get(id).filter(|tab| !tab.asleep) else {
            return false;
        };
        let in_sight = self.in_sight().contains(&id);
        match keeps {
            Keeps::SightOrInstance => !in_sight && (tab.heavy.is_some() || self.has_company(id)),
            Keeps::Sight => !in_sight,
            Keeps::Nothing => true,
        }
    }

    /// Whether another page of its instance is open.
    fn has_company(&self, id: TabId) -> bool {
        let Some(tab) = self.get(id) else {
            return false;
        };
        let mut others = self.list.iter().filter(|other| other.id != id);
        !tab.asleep && others.any(|other| other.instance == tab.instance && !other.asleep)
    }

    /// Whether this tab has the only page of its instance, so that a watcher has to
    /// listen in its place once it sleeps.
    pub fn is_last_awake(&self, id: TabId) -> bool {
        self.get(id).is_some_and(|tab| !tab.asleep) && !self.has_company(id)
    }

    /// The tabs nobody has looked at for a while, the most forgotten first, except
    /// the pinned ones and those that something `keeps` awake. When nothing keeps
    /// the ones in sight, nobody can see the window: they come last, as the last
    /// ones that the person saw, and whatever the limit, which counts from when a
    /// tab left the front.
    pub fn idle(&self, now: Instant, limit: Duration, keeps: Keeps) -> Vec<TabId> {
        let in_sight = self.in_sight();
        let shows = |tab: &Tab| in_sight.contains(&tab.id);
        let mut idle: Vec<&Tab> = self
            .list
            .iter()
            .filter(|tab| !tab.pinned && self.can_sleep(tab.id, keeps))
            .filter(|tab| shows(tab) || now.saturating_duration_since(tab.left) >= limit)
            .collect();
        idle.sort_by_key(|tab| (shows(tab), tab.left));
        idle.into_iter().map(|tab| tab.id).collect()
    }

    /// Marks the awake tabs whose page takes `ceiling` bytes or more, from what
    /// each page weighs. A page that nobody could weigh is not heavy. Returns
    /// whether the tabs would say something else now.
    pub fn weigh(&mut self, weights: &HashMap<TabId, u64>, ceiling: u64) -> bool {
        let mut differs = false;
        for tab in &mut self.list {
            let weight = weights.get(&tab.id).copied().filter(|_| !tab.asleep);
            let heavy = weight.filter(|weight| *weight >= ceiling).map(tenths);
            differs |= std::mem::replace(&mut tab.heavy, heavy) != heavy;
        }
        differs
    }

    /// The heavy pages that nobody has looked at for `grace`, the heaviest first.
    /// They sleep sooner than the idle ones, and also as the last page of their
    /// instance. `keeps` is as in [`Tabs::idle`].
    pub fn heavy(&self, now: Instant, grace: Duration, keeps: Keeps) -> Vec<TabId> {
        let idle = self.idle(now, grace, keeps).into_iter();
        let mut heavy: Vec<&Tab> = idle.filter_map(|id| self.get(id)).collect();
        heavy.retain(|tab| tab.heavy.is_some());
        // The order of the idle ones stays among those that weigh the same.
        heavy.sort_by_key(|tab| Reverse(tab.heavy));
        heavy.into_iter().map(|tab| tab.id).collect()
    }

    /// Counts another page for an awake tab, to take the place of the one it has.
    /// That one can be in sight, or the only one of its instance.
    pub fn renew(&mut self, id: TabId) -> Option<Tab> {
        let tab = self.get_mut(id).filter(|tab| !tab.asleep)?;
        tab.page += 1;
        tab.heavy = None;
        Some(tab.clone())
    }

    /// One sleeping tab for each instance that has no page to receive messages.
    pub fn unattended(&self) -> Vec<TabId> {
        let mut attended: Vec<InstanceId> = self
            .list
            .iter()
            .filter(|tab| !tab.asleep)
            .map(|tab| tab.instance)
            .collect();
        let mut wanted = Vec::new();
        for tab in &self.list {
            if !attended.contains(&tab.instance) {
                attended.push(tab.instance);
                wanted.push(tab.id);
            }
        }
        wanted
    }

    /// Moves a tab to a position, counted without the tab itself. Pinned tabs
    /// stay among the pinned ones, and the rest after them.
    pub fn move_to(&mut self, id: TabId, position: usize) {
        if let Some(from) = self.position(id) {
            let tab = self.list.remove(from);
            let (first, last) = if tab.pinned {
                (0, self.pinned())
            } else {
                (self.pinned(), self.list.len())
            };
            self.list.insert(position.clamp(first, last), tab);
        }
    }

    /// Moves the active tab, stopping at the ends.
    pub fn shift_active(&mut self, offset: isize) {
        if let Some((id, at)) = self.active.and_then(|id| Some((id, self.position(id)?))) {
            self.move_to(id, at.saturating_add_signed(offset));
        }
    }

    /// Returns false when the tab does not exist.
    pub fn activate(&mut self, id: TabId) -> bool {
        if self.position(id).is_none() {
            return false;
        }
        for before in self.in_sight() {
            if let Some(tab) = self.get_mut(before) {
                tab.left = Instant::now();
            }
        }
        self.active = Some(id);
        true
    }

    /// Closing the active tab activates the one at its side or, without one, the
    /// one that takes its place.
    pub fn close(&mut self, id: TabId) -> Option<Tab> {
        let at = self.position(id)?;
        let beside = self.in_sight().into_iter().find(|other| *other != id);
        if self.is_paired(id) {
            self.pair = None;
        }
        let tab = self.list.remove(at);
        if self.active == Some(id) {
            let next = self.list.get(at).or_else(|| self.list.last());
            self.active = beside.or(next.map(|tab| tab.id));
        }
        self.closed.push(tab.saved());
        if self.closed.len() > REMEMBERED_CLOSED_TABS {
            self.closed.remove(0);
        }
        Some(tab)
    }

    /// The last one closed comes first.
    pub fn closed(&self) -> impl Iterator<Item = &SavedTab> {
        self.closed.iter().rev()
    }

    /// Takes a tab out of the closed ones by its place in [`Tabs::closed`].
    pub fn take_closed(&mut self, place: usize) -> Option<SavedTab> {
        let at = self.closed.len().checked_sub(place + 1)?;
        Some(self.closed.remove(at))
    }

    pub fn forget_closed(&mut self, instance: InstanceId) {
        self.closed.retain(|tab| tab.instance != instance);
    }

    /// All tabs, the last one used first.
    pub fn recent(&self) -> Vec<TabId> {
        let mut tabs: Vec<&Tab> = self.list.iter().collect();
        tabs.sort_by_key(|tab| (self.active != Some(tab.id), std::cmp::Reverse(tab.left)));
        tabs.into_iter().map(|tab| tab.id).collect()
    }

    /// The instances that have tabs and none awake. Messages arrive through an open
    /// page, so each of them needs a watcher: a page out of sight that only listens.
    pub fn watched(&self) -> BTreeSet<InstanceId> {
        let of = |asleep| {
            let tabs = self.list.iter().filter(move |tab| tab.asleep == asleep);
            tabs.map(|tab| tab.instance)
        };
        let attended: BTreeSet<InstanceId> = of(false).collect();
        of(true).filter(|id| !attended.contains(id)).collect()
    }

    /// Unread messages of all the instances together. `watchers` is as in
    /// [`Tabs::unread_by_instance`].
    pub fn unread<'a>(&'a self, watchers: impl IntoIterator<Item = (InstanceId, &'a str)>) -> u32 {
        let counts = self.unread_by_instance(watchers).into_values();
        counts.fold(0, |sum, count| sum.saturating_add(count))
    }

    /// Unread messages of each instance that has any, from the titles of its awake
    /// tabs and of its watcher, which `watchers` gives. All its pages show the same
    /// number, so it counts once.
    pub fn unread_by_instance<'a>(
        &'a self,
        watchers: impl IntoIterator<Item = (InstanceId, &'a str)>,
    ) -> BTreeMap<InstanceId, u32> {
        let awake = self.list.iter().filter(|tab| !tab.asleep);
        let titles = awake.map(|tab| (tab.instance, tab.title.as_str()));
        let mut counts = BTreeMap::new();
        for (instance, title) in titles.chain(watchers) {
            let (count, _) = count(title).unwrap_or_default();
            let most = counts.entry(instance).or_insert(0);
            *most = count.max(*most);
        }
        counts.retain(|_, count| *count > 0);
        counts
    }

    /// The tab `offset` places away from the active one, wrapping around.
    pub fn neighbour(&self, offset: isize) -> Option<TabId> {
        let at = self.position(self.active?)? as isize;
        let len = self.list.len() as isize;
        Some(self.list[(at + offset).rem_euclid(len) as usize].id)
    }

    fn position(&self, id: TabId) -> Option<usize> {
        self.list.iter().position(|tab| tab.id == id)
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::*;

    fn tabs(n: usize) -> (Tabs, Vec<TabId>) {
        let mut tabs = Tabs::default();
        let instance = InstanceId::random();
        let ids = (0..n)
            .map(|i| {
                let url = Url::parse(&format!("https://erp.example.com/{i}")).unwrap();
                tabs.open(instance, url)
            })
            .collect();
        (tabs, ids)
    }

    #[test]
    fn a_tab_that_loads_later_does_not_bring_back_the_developer_mode() {
        let (mut tabs, ids) = tabs(2);
        for id in &ids {
            let tab = tabs.get_mut(*id).unwrap();
            tab.url = Url::parse("https://erp.example.com/odoo?debug=1").unwrap();
            tab.developer_mode = Some(DeveloperMode::On);
        }
        let plain = "https://erp.example.com/odoo";
        assert!(tabs.session().tabs.iter().all(|t| t.url.as_str() == plain));
        // The open page keeps its address.
        assert_ne!(tabs.get(ids[0]).unwrap().url.as_str(), plain);
        let asleep = tabs.sleep(ids[0], Keeps::SightOrInstance).unwrap();
        assert_eq!((asleep.url.as_str(), asleep.developer_mode), (plain, None));
        tabs.close(ids[1]);
        assert_eq!(tabs.take_closed(0).unwrap().url.as_str(), plain);
    }

    fn order(tabs: &Tabs) -> Vec<TabId> {
        tabs.list().iter().map(|tab| tab.id).collect()
    }

    #[test]
    fn opens_next_to_the_active_tab() {
        let (mut tabs, ids) = tabs(3);
        tabs.activate(ids[0]);
        let new = tabs.open(InstanceId::random(), Url::parse("https://a.test/").unwrap());
        assert_eq!(order(&tabs), [ids[0], new, ids[1], ids[2]]);
        assert_eq!(tabs.active(), Some(new));
    }

    #[test]
    fn closing_the_active_tab_activates_its_neighbour() {
        let (mut tabs, ids) = tabs(3);
        tabs.activate(ids[1]);
        tabs.close(ids[1]);
        assert_eq!(tabs.active(), Some(ids[2]));
        tabs.close(ids[2]);
        assert_eq!(tabs.active(), Some(ids[0]));
        tabs.close(ids[0]);
        assert_eq!(tabs.active(), None);
        assert_eq!(tabs.neighbour(1), None);
    }

    #[test]
    fn closing_another_tab_keeps_the_active_one() {
        let (mut tabs, ids) = tabs(3);
        tabs.close(ids[0]);
        assert_eq!(tabs.active(), Some(ids[2]));
        assert!(tabs.close(ids[0]).is_none());
        assert!(!tabs.activate(ids[0]));
    }

    #[test]
    fn neighbours_wrap_around() {
        let (tabs, ids) = tabs(3);
        assert_eq!(tabs.neighbour(1), Some(ids[0]));
        assert_eq!(tabs.neighbour(-1), Some(ids[1]));
    }

    #[test]
    fn reopens_in_reverse_order_and_forgets_the_oldest() {
        let (mut tabs, ids) = tabs(REMEMBERED_CLOSED_TABS + 5);
        for id in ids {
            tabs.close(id);
        }
        let mut reopened = 0;
        let mut last = None;
        while let Some(tab) = tabs.take_closed(0) {
            last.get_or_insert(tab.url);
            reopened += 1;
        }
        assert_eq!(reopened, REMEMBERED_CLOSED_TABS);
        assert_eq!(last.unwrap().path(), "/24");
    }

    #[test]
    fn moves_a_tab_and_keeps_it_active() {
        let (mut tabs, ids) = tabs(3);
        tabs.move_to(ids[2], 0);
        assert_eq!(order(&tabs), [ids[2], ids[0], ids[1]]);
        assert_eq!(tabs.active(), Some(ids[2]));
        tabs.move_to(ids[2], 99);
        assert_eq!(order(&tabs), ids);
        tabs.shift_active(1);
        assert_eq!(order(&tabs), ids);
        tabs.shift_active(-1);
        assert_eq!(order(&tabs), [ids[0], ids[2], ids[1]]);
    }

    const LATER: Duration = Duration::from_secs(3600);

    #[test]
    fn every_instance_keeps_a_tab_awake() {
        let (mut tabs, ids) = tabs(3);
        let other = tabs.open(InstanceId::random(), Url::parse("https://a.test/").unwrap());
        // The active tab belongs to another instance, so one of these must stay.
        assert_eq!(tabs.idle(Instant::now(), LATER, Keeps::SightOrInstance), []);
        assert_eq!(
            tabs.idle(Instant::now() + LATER, LATER, Keeps::SightOrInstance),
            ids
        );
        assert!(tabs.sleep(ids[0], Keeps::SightOrInstance).is_some());
        assert!(tabs.sleep(ids[0], Keeps::SightOrInstance).is_none());
        assert!(tabs.sleep(ids[1], Keeps::SightOrInstance).is_some());
        assert!(tabs.sleep(ids[2], Keeps::SightOrInstance).is_none());
        assert!(tabs.sleep(other, Keeps::SightOrInstance).is_none());
        assert_eq!(
            tabs.idle(Instant::now() + LATER, LATER, Keeps::SightOrInstance),
            []
        );
    }

    #[test]
    fn a_tab_that_wakes_gets_a_new_page() {
        let (mut tabs, ids) = tabs(2);
        assert!(!tabs.wake(ids[0]));
        let before = tabs.sleep(ids[0], Keeps::SightOrInstance).unwrap().page;
        assert!(tabs.wake(ids[0]));
        assert_ne!(tabs.get(ids[0]).unwrap().page, before);
    }

    #[test]
    fn restores_a_session_asleep() {
        let one = Instance::new("", Url::parse("https://one.test/").unwrap());
        let two = Instance::new("", Url::parse("https://two.test/").unwrap());
        let mut before = Tabs::default();
        for (instance, url) in [
            (&one, "https://one.test/a"),
            (&one, "https://one.test/b"),
            (&two, "https://two.test/c"),
            (&two, "https://evil.test/"),
        ] {
            before.open(instance.id, Url::parse(url).unwrap());
        }
        let second = before.list()[1].id;
        before.activate(second);
        before.get_mut(second).unwrap().title = "B".into();
        let saved = serde_json::to_string(&before.session()).unwrap();

        let mut after = Tabs::default();
        let instances = [one, two];
        after.restore(serde_json::from_str(&saved).unwrap(), &instances);
        assert_eq!(after.list().len(), 3);
        assert!(after.list().iter().all(|tab| tab.asleep));
        let active = after.active().unwrap();
        assert_eq!(after.get(active).unwrap().title, "B");
        after.wake(active);
        assert_eq!(after.unattended(), [after.list()[2].id]);

        let mut without = Tabs::default();
        without.restore(before.session(), &instances[1..]);
        assert_eq!(without.list().len(), 1);
        assert_eq!(without.active(), Some(without.list()[0].id));
    }

    #[test]
    fn a_pair_shows_whenever_one_of_the_two_is_active() {
        let (mut tabs, ids) = tabs(4);
        tabs.activate(ids[2]);
        tabs.pair_with_active(ids[2]);
        assert_eq!(tabs.in_sight(), [ids[2]]);
        tabs.pair_with_active(ids[0]);
        assert_eq!(tabs.in_sight(), [ids[2], ids[0]]);
        assert_eq!(tabs.active(), Some(ids[2]));
        // The sides stay put.
        tabs.activate(ids[0]);
        assert_eq!(tabs.in_sight(), [ids[2], ids[0]]);
        tabs.activate(ids[1]);
        assert_eq!(tabs.in_sight(), [ids[1]]);
        tabs.activate(ids[2]);
        assert_eq!(tabs.in_sight().len(), 2);
        // Closing one leaves the other, not the next in the list.
        tabs.close(ids[2]);
        assert_eq!(
            (tabs.active(), tabs.in_sight()),
            (Some(ids[0]), vec![ids[0]])
        );
        tabs.pair_with_active(ids[3]);
        tabs.separate();
        assert_eq!(tabs.in_sight(), [ids[0]]);
        assert!(!tabs.is_paired(ids[3]));
    }

    #[test]
    fn neither_of_a_pair_sleeps_while_it_shows() {
        let (mut tabs, ids) = tabs(3);
        tabs.activate(ids[0]);
        tabs.pair_with_active(ids[1]);
        let later = Instant::now() + Duration::from_secs(3600);
        assert_eq!(
            tabs.idle(later, Duration::from_secs(900), Keeps::SightOrInstance),
            [ids[2]]
        );
        assert!(tabs.sleep(ids[1], Keeps::SightOrInstance).is_none());
        // The person can still send it to sleep, and then it leaves the pair.
        assert_eq!(tabs.rest(ids[1]), Rest::Free(None));
        assert!(tabs.sleep(ids[1], Keeps::Sight).is_none());
        tabs.separate();
        assert!(tabs.sleep(ids[1], Keeps::Sight).is_some());
    }

    #[test]
    fn a_pair_comes_back_with_the_session() {
        let instance = Instance::new("x", Url::parse("https://erp.example.com").unwrap());
        let mut before = Tabs::default();
        let ids: Vec<_> = (0..3)
            .map(|i| {
                before.open(
                    instance.id,
                    instance.address.join(&format!("/{i}")).unwrap(),
                )
            })
            .collect();
        before.activate(ids[2]);
        before.pair_with_active(ids[0]);
        let session = before.session();
        let paths = |session: Session| {
            let mut tabs = Tabs::default();
            tabs.restore(session, std::slice::from_ref(&instance));
            let path = |id: TabId| tabs.get(id).unwrap().url.path().to_owned();
            tabs.in_sight().into_iter().map(path).collect::<Vec<_>>()
        };
        assert_eq!(paths(session.clone()), ["/2", "/0"]);
        let edited = |pair| Session {
            pair: Some(pair),
            ..session.clone()
        };
        assert_eq!(paths(edited((2, 9))), ["/2"]);
        assert_eq!(paths(edited((2, 2))), ["/2"]);
    }

    #[test]
    fn counts_unread_messages_once_per_instance() {
        let (mut tabs, ids) = tabs(2);
        let other = tabs.open(InstanceId::random(), Url::parse("https://a.test/").unwrap());
        for (id, title) in [
            (ids[0], "(3) Sales"),
            (ids[1], "(3) Contacts"),
            (other, "(2) Inbox"),
        ] {
            tabs.get_mut(id).unwrap().title = title.into();
        }
        assert_eq!(tabs.unread([]), 5);
        let first = tabs.get(ids[0]).unwrap().instance;
        let second = tabs.get(other).unwrap().instance;
        let each = |tabs: &Tabs| tabs.unread_by_instance([]);
        assert_eq!(each(&tabs), BTreeMap::from([(first, 3), (second, 2)]));
        tabs.get_mut(other).unwrap().title = "(draft) Inbox".into();
        assert_eq!(tabs.unread([]), 3);
        assert_eq!(each(&tabs), BTreeMap::from([(first, 3)]));
        assert_eq!(
            tabs.sleep(ids[0], Keeps::SightOrInstance).unwrap().title,
            "Sales"
        );
        assert_eq!(tabs.session().tabs[1].title, "Contacts");
    }

    #[test]
    fn lists_the_last_used_tabs_first() {
        let (mut tabs, ids) = tabs(3);
        tabs.activate(ids[0]);
        assert_eq!(tabs.recent(), [ids[0], ids[2], ids[1]]);
        tabs.close(ids[1]);
        tabs.close(ids[2]);
        let closed: Vec<_> = tabs.closed().map(|tab| tab.url.path()).collect();
        assert_eq!(closed, ["/2", "/1"]);
        assert_eq!(tabs.take_closed(1).unwrap().url.path(), "/1");
        assert!(tabs.take_closed(1).is_none());
    }

    #[test]
    fn pinned_tabs_go_first_and_stay_there() {
        let (mut tabs, ids) = tabs(4);
        tabs.pin(ids[2], true);
        tabs.pin(ids[0], true);
        assert_eq!(order(&tabs), [ids[2], ids[0], ids[1], ids[3]]);
        // Nobody crosses the border.
        tabs.move_to(ids[2], 3);
        assert_eq!(order(&tabs), [ids[0], ids[2], ids[1], ids[3]]);
        tabs.move_to(ids[3], 0);
        assert_eq!(order(&tabs), [ids[0], ids[2], ids[3], ids[1]]);
        tabs.activate(ids[0]);
        let new = tabs.open(InstanceId::random(), Url::parse("https://a.test/").unwrap());
        assert_eq!(order(&tabs), [ids[0], ids[2], new, ids[3], ids[1]]);
        tabs.pin(ids[0], false);
        assert_eq!(order(&tabs), [ids[2], ids[0], new, ids[3], ids[1]]);
    }

    #[test]
    fn pinned_tabs_do_not_leave_by_themselves() {
        let (mut tabs, ids) = tabs(4);
        tabs.pin(ids[0], true);
        assert_eq!(
            tabs.idle(Instant::now() + LATER, LATER, Keeps::SightOrInstance),
            [ids[1], ids[2]]
        );
        assert_eq!(tabs.closable(ids[2], false), [ids[1], ids[3]]);
        assert_eq!(tabs.closable(ids[1], true), [ids[2], ids[3]]);
        assert_eq!(tabs.closable(ids[0], true), [ids[1], ids[2], ids[3]]);
        assert_eq!(tabs.closable(ids[3], true), []);
        // The person can still ask for it.
        assert!(tabs.sleep(ids[0], Keeps::Sight).is_some());
    }

    const MINUTE: Duration = Duration::from_secs(60);
    const CEILING: u64 = 600 << 20;

    fn megabytes(of: &[(TabId, u64)]) -> HashMap<TabId, u64> {
        of.iter().map(|(id, weight)| (*id, weight << 20)).collect()
    }

    #[test]
    fn a_heavy_page_does_not_wait_as_long_to_sleep() {
        let (mut tabs, ids) = tabs(4);
        let weights = [(ids[0], 700), (ids[1], 599), (ids[2], 1500), (ids[3], 2000)];
        tabs.weigh(&megabytes(&weights), CEILING);
        // Not at once: the person may be going from one tab to another and back.
        assert_eq!(tabs.heavy(Instant::now(), MINUTE, Keeps::Sight), []);
        // The heaviest first. The one in sight stays, and the light one waits like
        // any other.
        let later = Instant::now() + MINUTE;
        assert_eq!(tabs.heavy(later, MINUTE, Keeps::Sight), [ids[2], ids[0]]);
        assert_eq!(
            tabs.idle(later, MINUTE, Keeps::SightOrInstance),
            [ids[0], ids[1], ids[2]]
        );
        assert_eq!(tabs.idle(later, LATER, Keeps::SightOrInstance), []);
    }

    #[test]
    fn a_heavy_page_that_cannot_sleep_keeps_its_mark() {
        let (mut tabs, ids) = tabs(3);
        tabs.pin(ids[0], true);
        tabs.activate(ids[2]);
        let weights = [(ids[0], 900), (ids[1], 800), (ids[2], 700)];
        tabs.weigh(&megabytes(&weights), CEILING);
        // One is pinned and one is in sight.
        assert_eq!(
            tabs.heavy(Instant::now() + LATER, MINUTE, Keeps::Sight),
            [ids[1]]
        );
        assert!(tabs.list().iter().all(|tab| tab.heavy.is_some()));
        // The mark goes with the page.
        assert_eq!(
            tabs.sleep(ids[1], Keeps::SightOrInstance).unwrap().heavy,
            None
        );
        assert_eq!(tabs.heavy(Instant::now() + LATER, MINUTE, Keeps::Sight), []);
    }

    #[test]
    fn a_heavy_page_sleeps_even_as_the_last_one_of_its_instance() {
        let (mut tabs, ids) = tabs(2);
        let alone = tabs.open(InstanceId::random(), Url::parse("https://a.test/").unwrap());
        let later = Instant::now() + LATER;
        // In sight it stays, however heavy.
        tabs.weigh(&megabytes(&[(alone, 900)]), CEILING);
        assert_eq!(tabs.heavy(later, MINUTE, Keeps::Sight), []);
        assert!(tabs.sleep(alone, Keeps::SightOrInstance).is_none());
        tabs.activate(ids[1]);
        // Light, it stays as well: a watcher in its place would free little.
        tabs.weigh(&HashMap::new(), CEILING);
        assert_eq!(tabs.idle(later, MINUTE, Keeps::SightOrInstance), [ids[0]]);
        assert!(tabs.sleep(alone, Keeps::SightOrInstance).is_none());
        tabs.weigh(&megabytes(&[(alone, 900)]), CEILING);
        assert_eq!(tabs.heavy(later, MINUTE, Keeps::Sight), [alone]);
        // Not a pinned one, which only the person sends to sleep.
        tabs.pin(alone, true);
        assert_eq!(tabs.heavy(later, MINUTE, Keeps::Sight), []);
        tabs.pin(alone, false);
        assert!(tabs.sleep(alone, Keeps::SightOrInstance).is_some());
        assert!(tabs.get(alone).unwrap().asleep);
    }

    #[test]
    fn pages_that_take_too_much_together_go_the_most_forgotten_first() {
        let (mut tabs, ids) = tabs(4);
        // The person went back to the first one for a moment.
        tabs.activate(ids[0]);
        tabs.activate(ids[3]);
        let later = Instant::now() + LATER;
        // Not the one in sight, nor one that was looked at a moment ago.
        assert_eq!(
            tabs.idle(later, MINUTE, Keeps::Sight),
            [ids[1], ids[2], ids[0]]
        );
        assert_eq!(tabs.idle(Instant::now(), MINUTE, Keeps::Sight), []);
        // One that sleeps has no page to give back.
        assert!(tabs.sleep(ids[2], Keeps::Sight).is_some());
        assert_eq!(tabs.idle(later, MINUTE, Keeps::Sight), [ids[1], ids[0]]);
        assert!(tabs.sleep(ids[2], Keeps::Sight).is_none());
    }

    #[test]
    fn the_last_page_of_an_instance_goes_too_when_they_take_too_much() {
        let (mut tabs, ids) = tabs(2);
        let alone = tabs.open(InstanceId::random(), Url::parse("https://a.test/").unwrap());
        tabs.activate(ids[1]);
        let later = Instant::now() + LATER;
        // Light, it stays for as long as only time has passed.
        assert_eq!(tabs.idle(later, MINUTE, Keeps::SightOrInstance), [ids[0]]);
        // A watcher receives its messages.
        assert_eq!(tabs.idle(later, MINUTE, Keeps::Sight), [ids[0], alone]);
        assert!(tabs.sleep(alone, Keeps::Sight).is_some());
        assert_eq!(tabs.watched().len(), 1);
    }

    #[test]
    fn a_window_that_nobody_sees_keeps_no_tab_awake() {
        let (mut tabs, ids) = tabs(4);
        tabs.activate(ids[1]);
        tabs.pair_with_active(ids[3]);
        let later = Instant::now() + LATER;
        // While somebody can see it, the two in sight stay.
        assert_eq!(tabs.idle(later, MINUTE, Keeps::Sight), [ids[0], ids[2]]);
        assert!(tabs.sleep(ids[3], Keeps::Sight).is_none());
        // Then nobody looks at them either. They go last, as the last ones that the
        // person saw, and however long ago they came into sight.
        assert_eq!(
            tabs.idle(later, MINUTE, Keeps::Nothing),
            [ids[0], ids[2], ids[1], ids[3]]
        );
        assert_eq!(
            tabs.idle(Instant::now(), MINUTE, Keeps::Nothing),
            [ids[1], ids[3]]
        );
        // The tab stays in its place, to wake there when the person comes back.
        assert!(tabs.sleep(ids[1], Keeps::Nothing).is_some());
        assert!(tabs.get(ids[1]).unwrap().asleep);
        assert_eq!(tabs.active(), Some(ids[1]));
        assert_eq!(tabs.in_sight(), [ids[1], ids[3]]);
        assert_eq!(
            tabs.idle(later, MINUTE, Keeps::Nothing),
            [ids[0], ids[2], ids[3]]
        );
    }

    #[test]
    fn a_heavy_page_in_sight_sleeps_once_nobody_sees_the_window() {
        let (mut tabs, ids) = tabs(3);
        let weights = [(ids[0], 700), (ids[1], 100), (ids[2], 900)];
        tabs.weigh(&megabytes(&weights), CEILING);
        let later = Instant::now() + MINUTE;
        assert_eq!(tabs.heavy(later, MINUTE, Keeps::Sight), [ids[0]]);
        // The heaviest first, as always. A light one is not for this rule.
        assert_eq!(tabs.heavy(later, MINUTE, Keeps::Nothing), [ids[2], ids[0]]);
        // Not a pinned one, which only the person sends to sleep.
        tabs.pin(ids[2], true);
        assert_eq!(tabs.heavy(later, MINUTE, Keeps::Nothing), [ids[0]]);
    }

    #[test]
    fn pinned_tabs_stay_awake_whatever_the_reason() {
        let (mut tabs, ids) = tabs(3);
        tabs.pin(ids[0], true);
        // Also the one in sight.
        tabs.pin(ids[2], true);
        tabs.weigh(&megabytes(&[(ids[0], 900), (ids[2], 900)]), CEILING);
        let later = Instant::now() + LATER;
        for keeps in [Keeps::SightOrInstance, Keeps::Sight, Keeps::Nothing] {
            assert_eq!(tabs.idle(later, MINUTE, keeps), [ids[1]]);
            assert_eq!(tabs.heavy(later, MINUTE, keeps), []);
        }
    }

    #[test]
    fn the_last_page_of_an_instance_is_the_one_that_a_watcher_replaces() {
        let (mut tabs, ids) = tabs(2);
        let other = tabs.open(InstanceId::random(), Url::parse("https://a.test/").unwrap());
        let last = |tabs: &Tabs| [ids[0], ids[1], other].map(|id| tabs.is_last_awake(id));
        assert_eq!(last(&tabs), [false, false, true]);
        tabs.sleep(ids[0], Keeps::Sight);
        // One that sleeps has no page to replace.
        assert_eq!(last(&tabs), [false, true, true]);
        tabs.wake(ids[0]);
        tabs.close(other);
        assert_eq!(last(&tabs), [false, false, false]);
    }

    #[test]
    fn an_instance_whose_tabs_all_sleep_needs_a_watcher() {
        let (mut tabs, ids) = tabs(2);
        let other = tabs.open(InstanceId::random(), Url::parse("https://a.test/").unwrap());
        let first = tabs.get(ids[0]).unwrap().instance;
        let second = tabs.get(other).unwrap().instance;
        // Each one has a page that receives its messages.
        assert_eq!(tabs.watched(), BTreeSet::new());
        tabs.sleep(ids[0], Keeps::SightOrInstance);
        assert_eq!(tabs.watched(), BTreeSet::new());
        tabs.sleep(ids[1], Keeps::Sight);
        assert_eq!(tabs.watched(), BTreeSet::from([first]));
        tabs.activate(ids[1]);
        tabs.sleep(other, Keeps::Sight);
        assert_eq!(tabs.watched(), BTreeSet::from([first, second]));
        tabs.wake(ids[0]);
        assert_eq!(tabs.watched(), BTreeSet::from([second]));
        // Without tabs there is nobody to tell.
        tabs.close(other);
        assert_eq!(tabs.watched(), BTreeSet::new());
    }

    #[test]
    fn the_title_of_a_watcher_counts_as_unread() {
        let (mut tabs, ids) = tabs(2);
        let other = tabs.open(InstanceId::random(), Url::parse("https://a.test/").unwrap());
        let first = tabs.get(ids[0]).unwrap().instance;
        let second = tabs.get(other).unwrap().instance;
        tabs.get_mut(other).unwrap().title = "(2) Inbox".into();
        tabs.sleep(ids[0], Keeps::Sight);
        tabs.sleep(ids[1], Keeps::Sight);
        let watchers = [(first, "(3) Odoo")];
        assert_eq!(tabs.unread(watchers), 5);
        assert_eq!(
            tabs.unread_by_instance(watchers),
            BTreeMap::from([(first, 3), (second, 2)])
        );
        // A tab that wakes while the watcher is still there says the same number.
        tabs.wake(ids[0]);
        tabs.get_mut(ids[0]).unwrap().title = "(3) Sales".into();
        assert_eq!(tabs.unread(watchers), 5);
        assert_eq!(tabs.unread([(first, "Odoo"), (second, "(draft) Odoo")]), 5);
    }

    #[test]
    fn weighing_only_counts_when_the_tabs_would_say_something_else() {
        let (mut tabs, ids) = tabs(2);
        let heavy = |tabs: &Tabs| tabs.get(ids[0]).unwrap().heavy;
        assert!(!tabs.weigh(&megabytes(&[(ids[0], 599)]), CEILING));
        assert!(tabs.weigh(&megabytes(&[(ids[0], 600)]), CEILING));
        assert_eq!(heavy(&tabs), Some(6));
        assert!(tabs.weigh(&megabytes(&[(ids[0], 1434)]), CEILING));
        assert_eq!(heavy(&tabs), Some(14));
        // A little more reads the same: 1.4 GB.
        assert!(!tabs.weigh(&megabytes(&[(ids[0], 1440)]), CEILING));
        assert!(tabs.weigh(&megabytes(&[(ids[0], 1500)]), CEILING));
        assert_eq!(heavy(&tabs), Some(15));
        // A page that nobody could weigh is not heavy, and one that is gone even less.
        assert!(tabs.weigh(&HashMap::new(), CEILING));
        assert_eq!(heavy(&tabs), None);
        assert!(tabs.sleep(ids[0], Keeps::SightOrInstance).is_some());
        assert!(!tabs.weigh(&megabytes(&[(ids[0], 1500)]), CEILING));
        assert_eq!(heavy(&tabs), None);
    }

    #[test]
    fn a_new_page_in_place_of_a_heavy_one_starts_light() {
        let (mut tabs, ids) = tabs(2);
        tabs.weigh(&megabytes(&[(ids[1], 900)]), CEILING);
        let before = tabs.get(ids[1]).unwrap().page;
        // Also the one in sight, which could not sleep.
        let renewed = tabs.renew(ids[1]).unwrap();
        assert_ne!(renewed.page, before);
        assert_eq!((renewed.heavy, renewed.asleep), (None, false));
        assert_eq!(tabs.get(ids[1]), Some(&renewed));
        // A tab without a page has none to replace.
        assert!(tabs.sleep(ids[0], Keeps::SightOrInstance).is_some());
        assert!(tabs.renew(ids[0]).is_none());
    }

    #[test]
    fn pinned_tabs_come_back_pinned() {
        let one = Instance::new("", Url::parse("https://one.test/").unwrap());
        let mut before = Tabs::default();
        for page in ["a", "b", "c"] {
            before.open(
                one.id,
                Url::parse("https://one.test/").unwrap().join(page).unwrap(),
            );
        }
        before.pin(before.list()[1].id, true);
        let saved = serde_json::to_string(&before.session()).unwrap();
        // A link opened the app, and its tab goes after the pinned ones.
        let mut after = Tabs::default();
        after.open(one.id, Url::parse("https://one.test/link").unwrap());
        let instances = [one];
        after.restore(serde_json::from_str(&saved).unwrap(), &instances);
        let paths: Vec<_> = after
            .list()
            .iter()
            .map(|tab| (tab.url.path(), tab.pinned))
            .collect();
        assert_eq!(
            paths,
            [("/b", true), ("/link", false), ("/a", false), ("/c", false)]
        );

        // What earlier versions saved has no pins.
        let old = saved
            .replace(",\"pinned\":true", "")
            .replace(",\"pinned\":false", "");
        assert!(!old.contains("pinned"));
        let mut after = Tabs::default();
        after.restore(serde_json::from_str(&old).unwrap(), &instances);
        assert!(after.list().iter().all(|tab| !tab.pinned));
        assert_eq!(after.list().len(), 3);
    }

    #[test]
    fn the_active_tab_leaves_its_place_to_rest() {
        let (mut tabs, ids) = tabs(3);
        assert_eq!(tabs.rest(ids[0]), Rest::Free(None));
        tabs.sleep(ids[1], Keeps::Sight);
        assert_eq!(tabs.rest(ids[1]), Rest::Asleep);
        // An awake one goes before a more recent one that has to load.
        assert_eq!(tabs.rest(ids[2]), Rest::Free(Some(ids[0])));
        tabs.sleep(ids[0], Keeps::Sight);
        assert!(matches!(tabs.rest(ids[2]), Rest::Free(Some(_))));

        // Also the last page of its instance: a watcher takes its messages. The one
        // that comes to the front can be of another instance.
        let other = tabs.open(InstanceId::random(), Url::parse("https://a.test/").unwrap());
        assert_eq!(tabs.rest(other), Rest::Free(Some(ids[2])));
        assert_eq!(tabs.rest(ids[2]), Rest::Free(None));
        assert!(tabs.sleep(ids[2], Keeps::Sight).is_some());
        // Not while it shows: first the other tab takes its place.
        assert!(tabs.sleep(other, Keeps::Sight).is_none());
        tabs.activate(ids[2]);
        assert!(tabs.sleep(other, Keeps::Sight).is_some());

        // The only tab has nobody to leave the front to.
        let (alone, ids) = self::tabs(1);
        assert_eq!(alone.rest(ids[0]), Rest::Alone);
    }

    #[test]
    fn a_link_stays_in_front_of_the_restored_tabs() {
        let one = Instance::new("", Url::parse("https://one.test/").unwrap());
        let mut before = Tabs::default();
        before.open(one.id, Url::parse("https://one.test/a").unwrap());
        let mut after = Tabs::default();
        let link = after.open(one.id, Url::parse("https://one.test/link").unwrap());
        after.restore(before.session(), &[one]);
        assert_eq!(after.active(), Some(link));
        assert_eq!(after.list().len(), 2);
    }
}

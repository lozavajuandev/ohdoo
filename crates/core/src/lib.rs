//! Rules that do not depend on any window system: which addresses count as an
//! instance, where a page may navigate, how tabs behave and how often a page
//! may call the app. Everything here is tested without opening a window.

pub mod agents;
pub mod debug;
pub mod favorites;
pub mod instance;
pub mod layout;
pub mod limit;
pub mod link;
pub mod mcp;
pub mod navigation;
pub mod record;
pub mod tabs;
pub mod zoom;

pub use debug::DeveloperMode;
pub use favorites::{Favorite, Favorites};
pub use instance::{
    AddressError, Changes, Instance, InstanceId, Kind, for_new_tab, give_colors, move_instance,
    parse_address,
};
pub use layout::{
    Area, Cover, EDGE, GLIDE, Preferences, SEEK, TabsSide, arrange, corner, glide, wants_tabs,
    watches_cursor,
};
pub use limit::RateLimiter;
pub use link::{SCHEME, has_credentials, is_web_link, linked_page, other_browser};
pub use navigation::{Decision, Frame, decide, is_inside, is_openable_externally};
pub use tabs::{Keeps, Rest, SavedTab, Session, Tab, TabId, Tabs, plain_title};
pub use zoom::Zoom;

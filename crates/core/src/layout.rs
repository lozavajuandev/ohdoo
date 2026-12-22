use std::time::Duration;

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TabsSide {
    #[default]
    Top,
    Left,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Preferences {
    pub tabs_side: TabsSide,
    /// Only an edge stays in sight; the tabs come out when the mouse touches it.
    pub tabs_hidden: bool,
}

/// In logical pixels, from the top left corner of the window.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Area {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

impl Area {
    /// The area `progress` of the way to `to`, from 0 (here) to 1 (there).
    pub fn toward(self, to: Area, progress: f64) -> Area {
        let at = |from: f64, to: f64| from + (to - from) * progress;
        Area {
            x: at(self.x, to.x),
            y: at(self.y, to.y),
            width: at(self.width, to.width),
            height: at(self.height, to.height),
        }
    }
}

/// How long the tabs take to come out or go away.
pub const GLIDE: Duration = Duration::from_millis(180);

/// How far the tabs have gone after `elapsed`, from 0 to 1. Fast at first and
/// slow at the end, like a drawer: a jump of the whole width is too sudden to
/// follow, and an even pace feels slow.
pub fn glide(elapsed: Duration) -> f64 {
    let time = (elapsed.as_secs_f64() / GLIDE.as_secs_f64()).min(1.0);
    1.0 - (1.0 - time).powi(3)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cover {
    /// Our own interface takes the whole window.
    Full,
    Page {
        /// Hidden tabs are out because the mouse is on them.
        revealed: bool,
    },
}

pub const STRIP: f64 = 40.0;
pub const SIDEBAR: f64 = 240.0;
pub const EDGE: f64 = 6.0;

/// Where our interface and the page go. With `floating`, revealed tabs on top
/// lie over the page, which keeps its size; otherwise the page makes room for
/// them. Tabs on the left always make room: over the page they would hide the
/// start of every line, the menu and the first column of every list.
pub fn arrange(
    (width, height): (f64, f64),
    preferences: Preferences,
    cover: Cover,
    floating: bool,
) -> (Area, Area) {
    let full = match preferences.tabs_side {
        TabsSide::Top => STRIP,
        TabsSide::Left => SIDEBAR,
    };
    let revealed = cover == Cover::Page { revealed: true };
    let shown = if preferences.tabs_hidden && !revealed {
        EDGE
    } else {
        full
    };
    let taken = if preferences.tabs_hidden && floating && preferences.tabs_side == TabsSide::Top {
        EDGE
    } else {
        shown
    };
    let window = Area {
        x: 0.0,
        y: 0.0,
        width,
        height,
    };
    let (tabs, page) = match preferences.tabs_side {
        TabsSide::Top => (
            Area {
                height: shown,
                ..window
            },
            Area {
                y: taken,
                height: (height - taken).max(0.0),
                ..window
            },
        ),
        TabsSide::Left => (
            Area {
                width: shown,
                ..window
            },
            Area {
                x: taken,
                width: (width - taken).max(0.0),
                ..window
            },
        ),
    };
    if cover == Cover::Full {
        (window, page)
    } else {
        (tabs, page)
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    const WINDOW: (f64, f64) = (1000.0, 700.0);
    const REVEALED: Cover = Cover::Page { revealed: true };
    const RESTING: Cover = Cover::Page { revealed: false };

    fn at(side: TabsSide, hidden: bool, cover: Cover, floating: bool) -> (Area, Area) {
        let preferences = Preferences {
            tabs_side: side,
            tabs_hidden: hidden,
        };
        arrange(WINDOW, preferences, cover, floating)
    }

    #[test]
    fn tabs_and_page_share_the_window_without_overlap() {
        for hidden in [false, true] {
            for cover in [REVEALED, RESTING] {
                let (tabs, page) = at(TabsSide::Top, hidden, cover, false);
                assert_eq!(page.y, tabs.height);
                assert_eq!(tabs.height + page.height, WINDOW.1);
                let (tabs, page) = at(TabsSide::Left, hidden, cover, false);
                assert_eq!(page.x, tabs.width);
                assert_eq!(tabs.width + page.width, WINDOW.0);
            }
        }
    }

    #[test]
    fn floating_tabs_on_top_do_not_move_the_page() {
        let (edge, resting) = at(TabsSide::Top, true, RESTING, true);
        let (tabs, revealed) = at(TabsSide::Top, true, REVEALED, true);
        assert_eq!(resting, revealed);
        assert!(tabs.height > edge.height);
    }

    #[test]
    fn tabs_on_the_left_never_cover_the_page() {
        for floating in [false, true] {
            for cover in [REVEALED, RESTING] {
                let (tabs, page) = at(TabsSide::Left, true, cover, floating);
                assert_eq!(page.x, tabs.width);
                assert_eq!(tabs.width + page.width, WINDOW.0);
            }
        }
    }

    #[test]
    fn a_glide_goes_one_way_from_start_to_end() {
        let (from, _) = at(TabsSide::Left, true, RESTING, true);
        let (to, _) = at(TabsSide::Left, true, REVEALED, true);
        assert_eq!(from.toward(to, glide(Duration::ZERO)), from);
        assert_eq!(from.toward(to, glide(GLIDE)), to);
        assert_eq!(from.toward(to, glide(GLIDE * 3)), to);
        let mut width = from.width;
        for step in 1..10 {
            let now = from.toward(to, glide(GLIDE * step / 10)).width;
            assert!(width < now && now < to.width, "{step}: {now}");
            width = now;
        }
        // Like a drawer: most of the way at the start, slow at the end.
        assert!(glide(GLIDE / 2) > 0.75);
    }

    #[test]
    fn our_interface_can_take_the_whole_window() {
        let (home, _) = at(TabsSide::Left, true, Cover::Full, true);
        assert_eq!((home.width, home.height), WINDOW);
    }

    #[test]
    fn a_tiny_window_never_gives_a_negative_size() {
        let left = Preferences {
            tabs_side: TabsSide::Left,
            tabs_hidden: false,
        };
        assert_eq!(arrange((100.0, 20.0), left, RESTING, true).1.width, 0.0);
    }

    #[test]
    fn unknown_or_missing_preferences_fall_back() {
        let read = |json: &str| serde_json::from_str::<Preferences>(json);
        assert_eq!(read("{}").unwrap(), Preferences::default());
        assert_eq!(
            read(r#"{"tabs_side":"left"}"#).unwrap().tabs_side,
            TabsSide::Left
        );
    }
}

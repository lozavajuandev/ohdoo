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

/// The line between two pages side by side, which shows the window behind.
pub const DIVIDER: f64 = 4.0;

impl Area {
    /// The left and the right half, for two pages side by side.
    pub fn halves(self) -> [Area; 2] {
        // A whole number, or the edge of a page would be blurry.
        let left = ((self.width - DIVIDER) / 2.0).floor().max(0.0);
        let right = (self.width - DIVIDER - left).max(0.0);
        [
            Area {
                width: left,
                ..self
            },
            Area {
                x: self.x + self.width - right,
                width: right,
                ..self
            },
        ]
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
/// How close to the edge the cursor brings hidden tabs out, and how much of
/// them stays in sight where the app cannot watch the cursor.
pub const EDGE: f64 = 6.0;

/// Where our interface and the page go. Hidden tabs keep their size outside
/// the window but for `edge`, so that they slide in rather than grow.
///
/// With `floating`, revealed tabs on top lie over the page, which keeps its
/// size; otherwise the page makes room for them. Tabs on the left always make
/// room: over the page they would hide the start of every line, the menu and
/// the first column of every list.
pub fn arrange(
    (width, height): (f64, f64),
    preferences: Preferences,
    cover: Cover,
    floating: bool,
    edge: f64,
) -> (Area, Area) {
    let full = match preferences.tabs_side {
        TabsSide::Top => STRIP,
        TabsSide::Left => SIDEBAR,
    };
    let revealed = cover == Cover::Page { revealed: true };
    let shown = if preferences.tabs_hidden && !revealed {
        edge
    } else {
        full
    };
    let taken = if preferences.tabs_hidden && floating && preferences.tabs_side == TabsSide::Top {
        edge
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
                y: shown - full,
                height: full,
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
                x: shown - full,
                width: full,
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

/// The box to find a text in a page. As tall as the bar of Odoo with its gap, so
/// that it covers no record.
pub const SEEK: (f64, f64) = (340.0, 40.0);
const SEEK_GAP: (f64, f64) = (12.0, 6.0);

/// Where that box goes: over its page, in the top right corner. Tabs on top that
/// came out over the page push it down.
pub fn corner(page: Area, tabs: Area, side: TabsSide) -> Area {
    let covered = match side {
        TabsSide::Top => tabs.y + tabs.height,
        TabsSide::Left => 0.0,
    };
    let width = SEEK.0.min(page.width - 2.0 * SEEK_GAP.0).max(0.0);
    Area {
        x: page.x + page.width - SEEK_GAP.0 - width,
        y: page.y.max(covered) + SEEK_GAP.1,
        width,
        height: SEEK.1,
    }
}

/// Whether hidden tabs should be out with the cursor at `at`, in logical
/// pixels from the top left corner of the window, or outside it with `None`.
/// The edge brings them out, and they stay while the cursor is on them.
pub fn wants_tabs(side: TabsSide, revealed: bool, at: Option<(f64, f64)>) -> bool {
    let Some((x, y)) = at else { return false };
    let along = match side {
        TabsSide::Top => y,
        TabsSide::Left => x,
    };
    let reach = match (side, revealed) {
        (_, false) => EDGE,
        (TabsSide::Top, true) => STRIP,
        (TabsSide::Left, true) => SIDEBAR,
    };
    along < reach
}

/// Whether there is a reason to look where the cursor is now. Only for hidden
/// tabs over a page: while they are out, to see it leave them, and while they are
/// in, to see it touch the edge of a window that has the keyboard, because
/// another window may lie over ours. The window is asked only when that decides.
pub fn watches_cursor(
    hidden: bool,
    page: bool,
    revealed: bool,
    focused: impl FnOnce() -> bool,
) -> bool {
    hidden && page && (revealed || focused())
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    const WINDOW: (f64, f64) = (1000.0, 700.0);
    const REVEALED: Cover = Cover::Page { revealed: true };
    const RESTING: Cover = Cover::Page { revealed: false };

    fn at(side: TabsSide, hidden: bool, cover: Cover, floating: bool) -> (Area, Area) {
        at_edge(side, hidden, cover, floating, 0.0)
    }

    fn at_edge(
        side: TabsSide,
        hidden: bool,
        cover: Cover,
        floating: bool,
        edge: f64,
    ) -> (Area, Area) {
        let preferences = Preferences {
            tabs_side: side,
            tabs_hidden: hidden,
        };
        arrange(WINDOW, preferences, cover, floating, edge)
    }

    #[test]
    fn two_pages_share_the_area_of_one() {
        for width in [1000.0, 761.0, 2.0] {
            let area = Area {
                x: 240.0,
                y: 40.0,
                width,
                height: 700.0,
            };
            let [left, right] = area.halves();
            assert_eq!((left.x, right.x + right.width), (area.x, area.x + width));
            assert!(left.width >= 0.0 && (right.width - left.width).abs() <= 1.0);
            if width > DIVIDER {
                assert_eq!(right.x - (left.x + left.width), DIVIDER);
            }
            assert_eq!((left.y, right.height), (area.y, area.height));
        }
    }

    #[test]
    fn tabs_and_page_share_the_window_without_overlap() {
        for edge in [0.0, EDGE] {
            for hidden in [false, true] {
                for cover in [REVEALED, RESTING] {
                    let (tabs, page) = at_edge(TabsSide::Top, hidden, cover, false, edge);
                    assert_eq!(page.y, (tabs.y + tabs.height).max(0.0));
                    assert_eq!(page.y + page.height, WINDOW.1);
                    let (tabs, page) = at_edge(TabsSide::Left, hidden, cover, false, edge);
                    assert_eq!(page.x, (tabs.x + tabs.width).max(0.0));
                    assert_eq!(page.x + page.width, WINDOW.0);
                }
            }
        }
    }

    #[test]
    fn hidden_tabs_leave_nothing_in_sight() {
        for floating in [false, true] {
            let (tabs, page) = at(TabsSide::Left, true, RESTING, floating);
            assert_eq!(tabs.x + tabs.width, 0.0);
            assert_eq!((page.x, page.width), (0.0, WINDOW.0));
            let (tabs, page) = at(TabsSide::Top, true, RESTING, floating);
            assert_eq!(tabs.y + tabs.height, 0.0);
            assert_eq!((page.y, page.height), (0.0, WINDOW.1));
        }
        // Where the cursor cannot be watched, an edge stays to touch.
        let (tabs, _) = at_edge(TabsSide::Left, true, RESTING, false, EDGE);
        assert_eq!(tabs.x + tabs.width, EDGE);
    }

    #[test]
    fn floating_tabs_on_top_do_not_move_the_page() {
        let (resting_tabs, resting) = at(TabsSide::Top, true, RESTING, true);
        let (tabs, revealed) = at(TabsSide::Top, true, REVEALED, true);
        assert_eq!(resting, revealed);
        assert!(tabs.y + tabs.height > resting_tabs.y + resting_tabs.height);
    }

    #[test]
    fn tabs_on_the_left_never_cover_the_page() {
        for floating in [false, true] {
            for cover in [REVEALED, RESTING] {
                let (tabs, page) = at(TabsSide::Left, true, cover, floating);
                assert_eq!(page.x, tabs.x + tabs.width);
                assert_eq!(page.x + page.width, WINDOW.0);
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
        let mut x = from.x;
        for step in 1..10 {
            let now = from.toward(to, glide(GLIDE * step / 10));
            assert!(x < now.x && now.x < to.x, "{step}: {now:?}");
            assert_eq!(now.width, to.width);
            x = now.x;
        }
        // Like a drawer: most of the way at the start, slow at the end.
        assert!(glide(GLIDE / 2) > 0.75);
    }

    #[test]
    fn the_cursor_at_the_edge_brings_the_tabs_out() {
        for (side, edge, inside, beyond) in [
            (TabsSide::Left, (0.0, 300.0), (200.0, 300.0), (300.0, 300.0)),
            (TabsSide::Top, (500.0, 0.0), (500.0, 30.0), (500.0, 50.0)),
        ] {
            assert!(wants_tabs(side, false, Some(edge)), "{side:?}");
            assert!(!wants_tabs(side, false, Some(inside)), "{side:?}");
            assert!(!wants_tabs(side, false, None), "{side:?}");
            // Once out, they stay while the cursor is on them.
            assert!(wants_tabs(side, true, Some(edge)), "{side:?}");
            assert!(wants_tabs(side, true, Some(inside)), "{side:?}");
            assert!(!wants_tabs(side, true, Some(beyond)), "{side:?}");
            assert!(!wants_tabs(side, true, None), "{side:?}");
        }
    }

    #[test]
    fn nobody_looks_for_the_cursor_unless_hidden_tabs_may_move() {
        let watches =
            |hidden, page, revealed, focused| watches_cursor(hidden, page, revealed, || focused);
        // Tabs in sight stay where they are, and hidden ones only move over a page.
        for (revealed, focused) in [(false, true), (true, true), (false, false)] {
            assert!(!watches(false, true, revealed, focused));
            assert!(!watches(true, false, revealed, focused));
        }
        // They come out in the window that has the keyboard, not under another one.
        assert!(watches(true, true, false, true));
        assert!(!watches(true, true, false, false));
        // Once out they have to go when the cursor leaves, whoever has the keyboard.
        assert!(watches(true, true, true, false));
    }

    #[test]
    fn the_window_is_asked_for_the_keyboard_only_when_that_decides() {
        let asked = std::cell::Cell::new(0);
        let focused = || {
            asked.set(asked.get() + 1);
            true
        };
        watches_cursor(false, true, false, focused);
        watches_cursor(true, false, false, focused);
        watches_cursor(true, true, true, focused);
        assert_eq!(asked.get(), 0);
        watches_cursor(true, true, false, focused);
        assert_eq!(asked.get(), 1);
    }

    #[test]
    fn the_box_to_find_a_text_stays_in_its_page_and_off_the_tabs() {
        for side in [TabsSide::Top, TabsSide::Left] {
            for hidden in [false, true] {
                for cover in [REVEALED, RESTING] {
                    for floating in [false, true] {
                        let (tabs, page) = at(side, hidden, cover, floating);
                        let [left, right] = page.halves();
                        for page in [page, left, right] {
                            let seek = corner(page, tabs, side);
                            assert!(seek.x > page.x && seek.width > 0.0);
                            assert!(seek.x + seek.width < page.x + page.width);
                            assert!(seek.y > page.y);
                            if side == TabsSide::Top {
                                assert!(seek.y > tabs.y + tabs.height);
                            }
                        }
                    }
                }
            }
        }
        let tiny = Area {
            x: 0.0,
            y: 0.0,
            width: 10.0,
            height: 10.0,
        };
        assert_eq!(corner(tiny, tiny, TabsSide::Left).width, 0.0);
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
        assert_eq!(
            arrange((100.0, 20.0), left, RESTING, true, 0.0).1.width,
            0.0
        );
    }

    #[test]
    fn unknown_or_missing_preferences_fall_back() {
        let read = |json: &str| serde_json::from_str::<Preferences>(json);
        assert_eq!(read("{}").unwrap(), Preferences::default());
        assert_eq!(
            read(r#"{"tabs_side":"left"}"#).unwrap().tabs_side,
            TabsSide::Left
        );
        // What a version with an icon in the menu bar of macOS saved.
        assert_eq!(
            read(r#"{"menu_bar_hidden":true}"#).unwrap(),
            Preferences::default()
        );
    }
}

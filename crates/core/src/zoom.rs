use serde::{Deserialize, Serialize};

/// How large the pages of an instance look, as a percentage.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Zoom(u16);

/// The ones of any browser.
const STEPS: [u16; 13] = [50, 67, 75, 80, 90, 100, 110, 125, 150, 175, 200, 250, 300];

impl Default for Zoom {
    fn default() -> Self {
        Self(100)
    }
}

impl Zoom {
    #[must_use]
    pub fn larger(self) -> Self {
        let next = STEPS.into_iter().find(|step| *step > self.0);
        Self(next.unwrap_or(STEPS[STEPS.len() - 1]))
    }

    #[must_use]
    pub fn smaller(self) -> Self {
        let next = STEPS.into_iter().rev().find(|step| *step < self.0);
        Self(next.unwrap_or(STEPS[0]))
    }

    /// The file can be edited, and a page of no size could not be fixed from the app.
    pub fn factor(self) -> f64 {
        f64::from(self.0.clamp(STEPS[0], STEPS[STEPS.len() - 1])) / 100.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn goes_step_by_step_and_stops_at_the_ends() {
        let normal = Zoom::default();
        assert_eq!(normal.factor(), 1.0);
        assert_eq!(normal.larger().factor(), 1.1);
        assert_eq!(normal.larger().smaller(), normal);
        let mut zoom = normal;
        for _ in 0..30 {
            zoom = zoom.larger();
        }
        assert_eq!(zoom.factor(), 3.0);
        for _ in 0..30 {
            zoom = zoom.smaller();
        }
        assert_eq!(zoom.factor(), 0.5);
    }

    #[test]
    fn a_file_edited_by_hand_cannot_hide_the_page() {
        for (written, factor) in [("0", 0.5), ("60000", 3.0), ("105", 1.05)] {
            let zoom: Zoom = serde_json::from_str(written).unwrap();
            assert_eq!(zoom.factor(), factor, "{written}");
            assert!((0.5..=3.0).contains(&zoom.larger().factor()));
        }
    }
}

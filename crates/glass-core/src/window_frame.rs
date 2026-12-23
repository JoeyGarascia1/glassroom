//! Where the window was when the app was last used.
use anyhow::Result;
use serde::{Deserialize, Serialize};
use std::path::Path;

/// In points, from the top left of the main screen.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct WindowFrame {
    #[serde(flatten)]
    pub rect: Rect,
    pub maximized: bool,
}

/// The strip at the top that the user drags the window by.
const TITLE_HEIGHT: f64 = 36.0;
/// How much of that strip has to be on a screen for the user to find and grab it.
const GRIP_WIDTH: f64 = 120.0;
const GRIP_HEIGHT: f64 = 20.0;

impl Rect {
    /// Width and height of the part both have in common.
    fn overlap(&self, other: &Rect) -> (f64, f64) {
        let span = |a: f64, a_len: f64, b: f64, b_len: f64| {
            ((a + a_len).min(b + b_len) - a.max(b)).max(0.0)
        };
        (
            span(self.x, self.width, other.x, other.width),
            span(self.y, self.height, other.y, other.height),
        )
    }
}

impl WindowFrame {
    /// `None` when there is no saved frame or it can't be read: the window then opens as usual.
    pub fn load(path: &Path) -> Option<Self> {
        serde_json::from_slice(&std::fs::read(path).ok()?).ok()
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        let tmp = path.with_extension(format!("json.tmp.{}", std::process::id()));
        std::fs::write(&tmp, serde_json::to_vec_pretty(self)?)?;
        std::fs::rename(&tmp, path)?;
        Ok(())
    }

    /// The frame for the screens connected now, or `None` when its top edge would be out of reach,
    /// for example because it was on a display that is gone.
    pub fn on(mut self, screens: &[Rect]) -> Option<Self> {
        let r = self.rect;
        if ![r.x, r.y, r.width, r.height].iter().all(|v| v.is_finite()) {
            return None;
        }
        let title = Rect { height: TITLE_HEIGHT, ..r };
        let screen = screens
            .iter()
            .map(|s| (s, title.overlap(s)))
            .filter(|(_, (w, h))| *w >= GRIP_WIDTH && *h >= GRIP_HEIGHT)
            .max_by(|a, b| a.1.0.total_cmp(&b.1.0))
            .map(|(s, _)| s)?;
        self.rect.width = r.width.min(screen.width);
        self.rect.height = r.height.min(screen.height);
        Some(self)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LAPTOP: Rect = Rect { x: 0.0, y: 0.0, width: 1512.0, height: 982.0 };
    const BESIDE: Rect = Rect { x: 1512.0, y: -200.0, width: 2560.0, height: 1440.0 };

    fn at(x: f64, y: f64, width: f64, height: f64) -> WindowFrame {
        WindowFrame { rect: Rect { x, y, width, height }, maximized: false }
    }

    #[test]
    fn a_frame_on_a_connected_screen_is_kept() {
        let right_half = at(756.0, 33.0, 756.0, 900.0);
        assert_eq!(right_half.on(&[LAPTOP]), Some(right_half));
        let outside = at(3000.0, 100.0, 900.0, 1200.0);
        assert_eq!(outside.on(&[LAPTOP, BESIDE]), Some(outside));
    }

    #[test]
    fn a_frame_nobody_could_reach_is_dropped() {
        // The display beside the laptop is unplugged
        assert_eq!(at(3000.0, 100.0, 900.0, 1200.0).on(&[LAPTOP]), None);
        // Only a sliver of the top edge would show
        assert_eq!(at(1480.0, 100.0, 900.0, 700.0).on(&[LAPTOP]), None);
        // The body is visible but the edge to drag by is above the screen
        assert_eq!(at(100.0, -300.0, 900.0, 700.0).on(&[LAPTOP]), None);
        assert_eq!(at(f64::NAN, 0.0, 900.0, 700.0).on(&[LAPTOP]), None);
        assert_eq!(at(0.0, 0.0, 900.0, 700.0).on(&[]), None);
    }

    #[test]
    fn a_frame_from_a_larger_screen_shrinks_to_this_one() {
        let big = at(0.0, 0.0, 2400.0, 1300.0).on(&[LAPTOP]).unwrap();
        assert_eq!((big.rect.width, big.rect.height), (1512.0, 982.0));
    }

    #[test]
    fn the_file_survives_a_round_trip_and_damage_is_ignored() {
        let path = std::env::temp_dir().join(format!("glassroom_frame_{}.json", uuid::Uuid::new_v4()));
        assert_eq!(WindowFrame::load(&path), None);
        let frame = WindowFrame { maximized: true, ..at(10.0, 40.0, 480.0, 420.0) };
        frame.save(&path).unwrap();
        assert_eq!(WindowFrame::load(&path), Some(frame));
        std::fs::write(&path, "{\"x\": 1").unwrap();
        assert_eq!(WindowFrame::load(&path), None);
        std::fs::remove_file(&path).unwrap();
    }
}

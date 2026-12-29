//! Where the alert appears: which screen, which of eight places, and how its
//! shape adapts to that place. Pure geometry; no window or platform API.
use serde::{Deserialize, Serialize};

/// Distance from the top or bottom of the work area for the corner places.
pub const INSET_LOGICAL: f32 = 48.0;

/// Eight places around a 3x3 grid, in reading order of a physical screen (left
/// to right). Each value is its cell; cell 4, the centre, is not offered.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AlertPosition {
    TopLeft = 0,
    TopCenter = 1,
    #[default]
    TopRight = 2,
    MiddleLeft = 3,
    MiddleRight = 5,
    BottomLeft = 6,
    BottomCenter = 7,
    BottomRight = 8,
}

/// The screen edge the alert is attached to. It enters from that edge, stays
/// flush with it, and rounds only the corners that face the screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Edge {
    Right,
    Left,
    Top,
    Bottom,
    /// Not attached, like the main window: every corner is rounded.
    None,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Area {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}
impl Area {
    pub fn width(&self) -> i32 {
        self.right - self.left
    }
    pub fn height(&self) -> i32 {
        self.bottom - self.top
    }
}

impl AlertPosition {
    pub const ALL: [Self; 8] = [
        Self::TopLeft,
        Self::TopCenter,
        Self::TopRight,
        Self::MiddleLeft,
        Self::MiddleRight,
        Self::BottomLeft,
        Self::BottomCenter,
        Self::BottomRight,
    ];
    pub fn index(self) -> usize {
        self as usize
    }
    pub fn from_index(index: i32) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|place| place.index() as i32 == index)
    }
    pub fn edge(self) -> Edge {
        match self {
            Self::TopLeft | Self::MiddleLeft | Self::BottomLeft => Edge::Left,
            Self::TopRight | Self::MiddleRight | Self::BottomRight => Edge::Right,
            Self::TopCenter => Edge::Top,
            Self::BottomCenter => Edge::Bottom,
        }
    }
    /// Top-left corner of an alert of `size` inside the `work` area. The alert
    /// never leaves the area, even when the area is smaller than expected.
    pub fn origin(self, work: Area, size: (i32, i32), inset: i32) -> (i32, i32) {
        let free_x = (work.width() - size.0).max(0);
        let free_y = (work.height() - size.1).max(0);
        let (column, row) = (self.index() % 3, self.index() / 3);
        let x = work.left + [0, free_x / 2, free_x][column];
        // The centre column is attached to the edge; the corners keep a margin.
        let inset = if column == 1 {
            0
        } else {
            inset.clamp(0, free_y)
        };
        let y = work.top + [inset, free_y / 2, free_y - inset][row];
        (x, y)
    }
}

impl Edge {
    /// Value used by the drawn alert (`ui/alert.slint`).
    pub fn index(self) -> i32 {
        self as i32
    }
    /// Visible rounded rectangle at `progress` (0 hidden, 1 complete), relative to
    /// the window. A side attached to the screen extends past the window by the
    /// radius, so its corners stay square. Nothing is ever drawn outside the
    /// window, so a neighbouring screen never shows a part of the alert.
    pub fn shape(self, width: i32, height: i32, radius: i32, progress: f32) -> Area {
        let shown = |length: i32| (length as f32 * progress.clamp(0.0, 1.0)).round() as i32;
        // Windows excludes the last row and column of a rounded region.
        let mut area = Area {
            left: 0,
            top: 0,
            right: width + 1,
            bottom: height + 1,
        };
        match self {
            Self::Right => {
                area.left = width - shown(width);
                area.right = width + radius;
            }
            Self::Left => {
                area.left = -radius;
                area.right = shown(width) + 1;
            }
            Self::Top => {
                area.top = -radius;
                area.bottom = shown(height) + 1;
            }
            Self::Bottom => {
                area.top = height - shown(height);
                area.bottom = height + radius;
            }
            Self::None => {
                let hidden = (width - shown(width)) / 2;
                area.left = hidden;
                area.right = width - hidden + 1;
            }
        }
        area
    }
}

/// Which screen shows the alert. Stored as one short text value.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "String", into = "String")]
pub enum AlertScreen {
    /// The main screen of the system: predictable, and the default.
    #[default]
    Main,
    /// The screen that has the window in use.
    Active,
    /// One screen by its device identity. Falls back to the main screen while
    /// it is disconnected, so an alert is never lost.
    Device(String),
}
impl AlertScreen {
    pub fn id(&self) -> &str {
        match self {
            Self::Main => "main",
            Self::Active => "active",
            Self::Device(id) => id,
        }
    }
    pub fn is_valid(&self) -> bool {
        let id = self.id();
        !id.is_empty() && id.len() <= 512 && !id.chars().any(char::is_control)
    }
}
impl From<String> for AlertScreen {
    fn from(id: String) -> Self {
        match id.as_str() {
            "main" => Self::Main,
            "active" => Self::Active,
            _ => Self::Device(id),
        }
    }
}
impl From<AlertScreen> for String {
    fn from(screen: AlertScreen) -> Self {
        screen.id().into()
    }
}

/// Where a screen sits relative to the main one, to tell equal screens apart.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Left,
    Right,
    Above,
    Below,
}
pub fn side_of(screen: Area, main: Area) -> Side {
    let dx = (screen.left + screen.right) - (main.left + main.right);
    let dy = (screen.top + screen.bottom) - (main.top + main.bottom);
    // Screens that do not overlap horizontally are beside each other.
    if screen.right <= main.left || screen.left >= main.right || dx.abs() > dy.abs() {
        if dx < 0 { Side::Left } else { Side::Right }
    } else if dy < 0 {
        Side::Above
    } else {
        Side::Below
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const WORK: Area = Area {
        left: -1080,
        top: -571,
        right: 0,
        bottom: 1301,
    };
    const SIZE: (i32, i32) = (360, 110);

    #[test]
    fn every_place_is_inside_the_work_area_and_touch_their_own_edge() {
        for place in AlertPosition::ALL {
            assert_eq!(AlertPosition::from_index(place.index() as i32), Some(place));
            let (x, y) = place.origin(WORK, SIZE, 48);
            assert!(x >= WORK.left && x + SIZE.0 <= WORK.right, "{place:?}");
            assert!(y >= WORK.top && y + SIZE.1 <= WORK.bottom, "{place:?}");
            match place.edge() {
                Edge::Left => assert_eq!(x, WORK.left),
                Edge::Right => assert_eq!(x + SIZE.0, WORK.right),
                Edge::Top => assert_eq!(y, WORK.top),
                Edge::Bottom => assert_eq!(y + SIZE.1, WORK.bottom),
                Edge::None => panic!("{place:?} is not attached to an edge"),
            }
        }
        // The centre cell is not a place.
        assert_eq!(AlertPosition::from_index(4), None);
        assert_eq!(AlertPosition::from_index(-1), None);
        assert_eq!(AlertPosition::from_index(9), None);
        // The corners keep the original margin, the same at the top and bottom.
        assert_eq!(AlertPosition::TopRight.origin(WORK, SIZE, 48).1, -571 + 48);
        assert_eq!(
            AlertPosition::BottomLeft.origin(WORK, SIZE, 48).1,
            1301 - 48 - 110
        );
    }
    #[test]
    fn a_tiny_area_never_pushes_the_alert_above_or_left_of_it() {
        let tiny = Area {
            left: 10,
            top: 20,
            right: 200,
            bottom: 90,
        };
        for place in AlertPosition::ALL {
            assert_eq!(place.origin(tiny, SIZE, 48), (10, 20));
        }
    }
    #[test]
    fn the_reveal_grows_from_the_attached_edge_to_the_whole_alert() {
        let (w, h, r) = (360, 110, 12);
        for edge in [Edge::Right, Edge::Left, Edge::Top, Edge::Bottom, Edge::None] {
            let full = edge.shape(w, h, r, 1.0);
            assert!(full.left <= 0 && full.top <= 0, "{edge:?}");
            assert!(full.right > w && full.bottom > h, "{edge:?}");
            let mut last = -1;
            for step in 0..=10 {
                let part = edge.shape(w, h, r, step as f32 / 10.0);
                let seen = (part.right.min(w + 1) - part.left.max(0)).max(0)
                    * (part.bottom.min(h + 1) - part.top.max(0)).max(0);
                assert!(seen >= last, "{edge:?} shrinks while opening");
                last = seen;
            }
        }
        // Only the attached side runs past the window, so only it is square.
        assert_eq!(Edge::Right.shape(w, h, r, 1.0).right, w + r);
        assert_eq!(Edge::Left.shape(w, h, r, 1.0).left, -r);
        assert_eq!(Edge::Top.shape(w, h, r, 1.0).top, -r);
        assert_eq!(Edge::Bottom.shape(w, h, r, 1.0).bottom, h + r);
        assert_eq!(Edge::None.shape(w, h, r, 1.0).left, 0);
    }
    #[test]
    fn a_screen_choice_is_one_text_value() {
        for (screen, text) in [
            (AlertScreen::Main, "\"main\""),
            (AlertScreen::Active, "\"active\""),
            (AlertScreen::Device("test-screen".into()), "\"test-screen\""),
        ] {
            assert_eq!(serde_json::to_string(&screen).unwrap(), text);
            assert_eq!(serde_json::from_str::<AlertScreen>(text).unwrap(), screen);
            assert!(screen.is_valid());
        }
        for bad in ["", "x\n", &"x".repeat(513)] {
            assert!(!AlertScreen::from(bad.to_string()).is_valid());
        }
    }
    #[test]
    fn screens_are_described_by_their_side_of_the_main_one() {
        let main = Area {
            left: 0,
            top: 0,
            right: 2560,
            bottom: 1440,
        };
        let at = |left, top, right, bottom| {
            side_of(
                Area {
                    left,
                    top,
                    right,
                    bottom,
                },
                main,
            )
        };
        assert_eq!(at(-1080, -571, 0, 1349), Side::Left);
        assert_eq!(at(2560, 900, 3640, 2820), Side::Right);
        assert_eq!(at(300, -1080, 2220, 0), Side::Above);
        assert_eq!(at(0, 1440, 1920, 2520), Side::Below);
    }
}

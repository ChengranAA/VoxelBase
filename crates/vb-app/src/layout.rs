//! Screen layout in device pixels.

use vb_render::Plane;

/// Pixel rectangle in the composed frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rect {
    pub x: u32,
    pub y: u32,
    pub w: u32,
    pub h: u32,
}

impl Rect {
    pub fn contains(&self, x: f64, y: f64) -> bool {
        x >= self.x as f64
            && y >= self.y as f64
            && x < (self.x + self.w) as f64
            && y < (self.y + self.h) as f64
    }
}

/// 2×2 grid: axial | coronal / sagittal | info.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Layout {
    pub panes: [(Plane, Rect); 3],
    pub info: Rect,
}

pub const GAP: u32 = 2;
pub const BACKGROUND: [u8; 4] = [24, 24, 28, 255];

impl Layout {
    pub fn new(width: u32, height: u32) -> Self {
        let w0 = width.saturating_sub(GAP) / 2;
        let h0 = height.saturating_sub(GAP) / 2;
        let (x1, y1) = (w0 + GAP, h0 + GAP);
        let (w1, h1) = (width.saturating_sub(x1), height.saturating_sub(y1));
        Self {
            panes: [
                (
                    Plane::Axial,
                    Rect {
                        x: 0,
                        y: 0,
                        w: w0,
                        h: h0,
                    },
                ),
                (
                    Plane::Coronal,
                    Rect {
                        x: x1,
                        y: 0,
                        w: w1,
                        h: h0,
                    },
                ),
                (
                    Plane::Sagittal,
                    Rect {
                        x: 0,
                        y: y1,
                        w: w0,
                        h: h1,
                    },
                ),
            ],
            info: Rect {
                x: x1,
                y: y1,
                w: w1,
                h: h1,
            },
        }
    }

    pub fn pane_at(&self, x: f64, y: f64) -> Option<(Plane, Rect)> {
        self.panes.iter().copied().find(|(_, r)| r.contains(x, y))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layout_is_a_2x2_grid() {
        let l = Layout::new(802, 602);
        assert_eq!(
            l.panes[0].1,
            Rect {
                x: 0,
                y: 0,
                w: 400,
                h: 300
            }
        );
        assert_eq!(
            l.panes[1].1,
            Rect {
                x: 402,
                y: 0,
                w: 400,
                h: 300
            }
        );
        assert_eq!(
            l.panes[2].1,
            Rect {
                x: 0,
                y: 302,
                w: 400,
                h: 300
            }
        );
        assert_eq!(l.pane_at(401.0, 10.0), None, "gap");
        assert_eq!(l.pane_at(500.0, 500.0), None, "info pane");
    }
}

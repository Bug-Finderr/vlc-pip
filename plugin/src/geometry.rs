//! Where the floating window goes and how big it is. `shape` is the picture's width and height.
use windows_sys::Win32::Foundation::{POINT, RECT};

const MIN_WIDTH: i64 = 256;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Corner {
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
}

impl Corner {
    pub fn parse(code: &str) -> Self {
        match code {
            "tl" => Self::TopLeft,
            "tr" => Self::TopRight,
            "bl" => Self::BottomLeft,
            _ => Self::BottomRight,
        }
    }

    pub fn code(self) -> &'static str {
        match self {
            Self::TopLeft => "tl",
            Self::TopRight => "tr",
            Self::BottomLeft => "bl",
            Self::BottomRight => "br",
        }
    }

    pub fn nearest(window: &RECT, work: &RECT) -> Self {
        let left = window.left + window.right < work.left + work.right;
        let top = window.top + window.bottom < work.top + work.bottom;
        match (top, left) {
            (true, true) => Self::TopLeft,
            (true, false) => Self::TopRight,
            (false, true) => Self::BottomLeft,
            (false, false) => Self::BottomRight,
        }
    }

    /// A rect of this size sitting in this corner of `area`.
    pub fn place(self, (w, h): (i32, i32), area: &RECT) -> RECT {
        let left = match self {
            Self::TopLeft | Self::BottomLeft => area.left,
            Self::TopRight | Self::BottomRight => area.right - w,
        };
        let top = match self {
            Self::TopLeft | Self::TopRight => area.top,
            Self::BottomLeft | Self::BottomRight => area.bottom - h,
        };
        RECT { left, top, right: left + w, bottom: top + h }
    }
}

/// Slides a window that sticks out of `area` back in.
pub fn pull_inside(window: &RECT, area: &RECT) -> RECT {
    let shift = |low: i32, high: i32, from: i32, to: i32| (to - high).min(0).max(from - low);
    let x = shift(window.left, window.right, area.left, area.right);
    let y = shift(window.top, window.bottom, area.top, area.bottom);
    RECT {
        left: window.left + x,
        top: window.top + y,
        right: window.right + x,
        bottom: window.bottom + y,
    }
}

pub fn inset(area: &RECT, margin: i32) -> RECT {
    RECT {
        left: area.left + margin,
        top: area.top + margin,
        right: area.right - margin,
        bottom: area.bottom - margin,
    }
}

/// The size for a wanted width: the picture's shape, at most 80% of the work area.
/// The minimum width wins where the two disagree.
pub fn fit(width: i32, shape: (i32, i32), work: &RECT) -> (i32, i32) {
    let (sw, sh) = (i64::from(shape.0.max(1)), i64::from(shape.1.max(1)));
    let max_w = i64::from(work.right - work.left) * 4 / 5;
    let max_h = i64::from(work.bottom - work.top) * 4 / 5;
    let w = i64::from(width).min(max_w).min(max_h * sw / sh).max(MIN_WIDTH);
    let h = ((w * sh + sw / 2) / sw).max(1);
    (w as i32, h as i32)
}

/// Which edges a point touches: -1 left or top, 1 right or bottom, 0 neither.
pub fn edges(point: POINT, window: &RECT, band: i32) -> (i32, i32) {
    let side = |p, low, high| if p < low + band { -1 } else { i32::from(p >= high - band) };
    (side(point.x, window.left, window.right), side(point.y, window.top, window.bottom))
}

/// Holds the picture's shape while the user drags `edges`. The opposite side stays put,
/// and a single edge grows evenly to both sides of the window it started from.
pub fn resize(
    start: &RECT,
    dragged: &RECT,
    edges: (i32, i32),
    shape: (i32, i32),
    work: &RECT,
) -> RECT {
    let (w, h) = (dragged.right - dragged.left, dragged.bottom - dragged.top);
    let width_from_height = (i64::from(h) * i64::from(shape.0) / i64::from(shape.1.max(1))) as i32;
    let width = match edges {
        (0, _) => width_from_height,
        (_, 0) => w,
        _ => w.max(width_from_height),
    };
    let (w, h) = fit(width, shape, work);
    let place = |edge, low, high, size| match edge {
        -1 => high - size,
        0 => (low + high - size) / 2,
        _ => low,
    };
    let left = place(edges.0, start.left, start.right, w);
    let top = place(edges.1, start.top, start.bottom, h);
    RECT { left, top, right: left + w, bottom: top + h }
}

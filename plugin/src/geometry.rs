//! `shape` is the picture's width and height.
#[cfg(windows)]
pub use windows_sys::Win32::Foundation::{POINT as Point, RECT as Rect};

#[cfg(not(windows))]
#[derive(Clone, Copy)]
pub struct Point {
    pub x: i32,
    pub y: i32,
}

#[cfg(not(windows))]
#[derive(Clone, Copy, PartialEq)]
pub struct Rect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

pub const MIN_WIDTH: i32 = 256;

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

    pub fn nearest(window: &Rect, work: &Rect) -> Self {
        let left = window.left + window.right < work.left + work.right;
        let top = window.top + window.bottom < work.top + work.bottom;
        match (top, left) {
            (true, true) => Self::TopLeft,
            (true, false) => Self::TopRight,
            (false, true) => Self::BottomLeft,
            (false, false) => Self::BottomRight,
        }
    }

    pub fn place(self, (w, h): (i32, i32), area: &Rect) -> Rect {
        let left = match self {
            Self::TopLeft | Self::BottomLeft => area.left,
            Self::TopRight | Self::BottomRight => area.right - w,
        };
        let top = match self {
            Self::TopLeft | Self::TopRight => area.top,
            Self::BottomLeft | Self::BottomRight => area.bottom - h,
        };
        Rect { left, top, right: left + w, bottom: top + h }
    }
}

pub fn pull_inside(window: &Rect, area: &Rect) -> Rect {
    let shift = |low: i32, high: i32, from: i32, to: i32| (to - high).min(0).max(from - low);
    let x = shift(window.left, window.right, area.left, area.right);
    let y = shift(window.top, window.bottom, area.top, area.bottom);
    Rect {
        left: window.left + x,
        top: window.top + y,
        right: window.right + x,
        bottom: window.bottom + y,
    }
}

pub fn inset(area: &Rect, margin: i32) -> Rect {
    Rect {
        left: area.left + margin,
        top: area.top + margin,
        right: area.right - margin,
        bottom: area.bottom - margin,
    }
}

pub fn fit(width: i32, (sw, sh): (i32, i32), work: &Rect) -> (i32, i32) {
    let max_w = (work.right - work.left) * 4 / 5;
    let max_h = (work.bottom - work.top) * 4 / 5;
    let w = width.min(max_w).min(max_h * sw / sh).max(MIN_WIDTH);
    (w, ((w * sh + sw / 2) / sw).max(1))
}

/// Which edges a point touches: -1 left or top, 1 right or bottom, 0 neither.
pub fn edges(point: Point, window: &Rect, band: i32) -> (i32, i32) {
    let side = |p, low, high| if p < low + band { -1 } else { i32::from(p >= high - band) };
    (side(point.x, window.left, window.right), side(point.y, window.top, window.bottom))
}

/// Where the window goes once the mouse has moved it, or the edges it grabbed, by `(x, y)`.
pub fn drag(
    start: &Rect,
    (x, y): (i32, i32),
    edges: (i32, i32),
    shape: (i32, i32),
    work: &Rect,
) -> Rect {
    if edges == (0, 0) {
        return Rect {
            left: start.left + x,
            top: start.top + y,
            right: start.right + x,
            bottom: start.bottom + y,
        };
    }
    let w = start.right - start.left + edges.0 * x;
    let h = start.bottom - start.top + edges.1 * y;
    let width_from_height = h * shape.0 / shape.1;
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
    Rect { left, top, right: left + w, bottom: top + h }
}

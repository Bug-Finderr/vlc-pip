//! The plugin's pure rules. Its DLL cannot load outside VLC, so the sources are included.
#[path = "../src/config.rs"]
#[allow(dead_code)]
mod config;
#[path = "../src/geometry.rs"]
#[allow(dead_code)]
mod geometry;

use config::Config;
use geometry::{Corner, edges, fit, pull_inside, resize};
use windows_sys::Win32::Foundation::{POINT, RECT};

const WORK: RECT = RECT { left: 0, top: 0, right: 1920, bottom: 1040 };

fn rect(left: i32, top: i32, w: i32, h: i32) -> RECT {
    RECT { left, top, right: left + w, bottom: top + h }
}

fn parts(r: RECT) -> (i32, i32, i32, i32) {
    (r.left, r.top, r.right - r.left, r.bottom - r.top)
}

#[test]
fn size_follows_the_picture() {
    assert_eq!(fit(480, (1920, 1080), &WORK), (480, 270));
    assert_eq!(fit(480, (1920, 800), &WORK), (480, 200));
    assert_eq!(fit(4000, (16, 9), &WORK), (1479, 832), "80% of the height");
    assert_eq!(fit(480, (9, 32), &WORK), (256, 910), "the minimum width beats the cap");
}

#[test]
fn resizing_keeps_shape_and_the_opposite_side() {
    let start = rect(1000, 500, 480, 270);
    let drag = |dragged, edges| parts(resize(&start, &dragged, edges, (16, 9), &WORK));
    let top_left = RECT { left: 840, top: 480, ..start };
    assert_eq!(drag(top_left, (-1, -1)), (840, 410, 640, 360));
    let right = RECT { right: 1640, ..start };
    assert_eq!(drag(right, (1, 0)), (1000, 455, 640, 360));
    let bottom = RECT { bottom: 860, ..start };
    assert_eq!(drag(bottom, (0, 1)), (920, 500, 640, 360));
}

#[test]
fn a_taller_next_video_stays_on_screen() {
    assert_eq!(parts(pull_inside(&rect(900, 350, 480, 831), &WORK)), (900, 209, 480, 831));
    assert_eq!(parts(pull_inside(&rect(-50, -60, 480, 270), &WORK)), (0, 0, 480, 270));
    assert_eq!(parts(pull_inside(&rect(900, 350, 480, 270), &WORK)), (900, 350, 480, 270));
}

#[test]
fn edges_beat_the_middle() {
    let window = rect(100, 100, 480, 270);
    let at = |x, y| edges(POINT { x, y }, &window, 12);
    assert_eq!((at(300, 200), at(111, 200), at(568, 369)), ((0, 0), (-1, 0), (1, 1)));
}

#[test]
fn corners_place_and_find_themselves() {
    for corner in [Corner::TopLeft, Corner::TopRight, Corner::BottomLeft, Corner::BottomRight] {
        let window = corner.place((480, 270), &WORK);
        assert_eq!(Corner::nearest(&window, &WORK), corner);
        assert_eq!(Corner::parse(corner.code()), corner);
    }
}

#[test]
fn config_reads_back_and_survives_bad_values() {
    let config = Config { width: 640, corner: Corner::TopRight, margin: 8 };
    assert_eq!(Config::parse(&config.to_string()), config);
    assert_eq!(Config::parse("w=640"), Config { width: 640, ..Config::DEFAULT });
    assert_eq!(Config::parse("w=0 m=x c=?"), Config::DEFAULT);
}

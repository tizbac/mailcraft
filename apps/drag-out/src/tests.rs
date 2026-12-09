// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The `text/uri-list` a dragged file goes as: `file://` and the path, with every byte a URI
//! does not allow written as `%XX`.

#[cfg(any(target_os = "linux", target_os = "freebsd"))]
use std::path::Path;

#[cfg(any(target_os = "linux", target_os = "freebsd"))]
#[test]
fn a_path_becomes_a_file_uri() {
    assert_eq!(super::file_uri_path(Path::new("/tmp/a.eml")), "/tmp/a.eml");
    assert_eq!(super::file_uri_path(Path::new("/tmp/hello world.eml")), "/tmp/hello%20world.eml");
    assert_eq!(super::file_uri_path(Path::new("/tmp/100%.eml")), "/tmp/100%25.eml");
    assert_eq!(super::file_uri_path(Path::new("/tmp/Café.eml")), "/tmp/Caf%C3%A9.eml");
    assert_eq!(super::file_uri_path(Path::new("/tmp/a#b?c.eml")), "/tmp/a%23b%3Fc.eml");
    assert_eq!(super::file_uri_path(Path::new("/")), "/");
}

#[cfg(any(target_os = "linux", target_os = "freebsd"))]
#[test]
fn a_drag_carries_one_uri_a_line() {
    let list = super::uri_list(&[Path::new("/tmp/one.eml"), Path::new("/tmp/two eml.msg")]);
    assert_eq!(list, "file:///tmp/one.eml\r\nfile:///tmp/two%20eml.msg\r\n");
}

/// The picture beside the pointer is the small icon: Windows draws a drag preview at the image's
/// own size, so a 256 px icon follows the pointer as a big square.
#[test]
fn the_drag_picture_is_a_small_png() {
    let icon = super::DRAG_ICON;
    assert!(icon.len() > 24, "the picture is a png with its header");
    assert!(icon.starts_with(b"\x89PNG\r\n\x1a\n"), "the picture is a png");
    let width = u32::from_be_bytes([icon[16], icon[17], icon[18], icon[19]]);
    let height = u32::from_be_bytes([icon[20], icon[21], icon[22], icon[23]]);
    assert_eq!((width, height), (32, 32), "the picture beside the pointer is 32 px, not the 256 px icon");
}

/// The Wayland drag's icon is drawn here, in code: a rounded blue square with the paper of an
/// envelope on it. Its corners are left out, and every pixel is either opaque or see-through —
/// the compositor draws it as it is, so a half-transparent edge would read as a blur.
#[cfg(target_os = "linux")]
#[test]
fn the_wayland_drag_icon_is_blue_paper_and_nothing() {
    use super::wayland::{ICON, pixels};
    let icon = pixels();
    // One pixel as red, green, blue and alpha, from the little-endian blue, green, red, alpha
    // order `wl_shm` takes.
    let at = |x: i32, y: i32| {
        let i = ((y * ICON + x) * 4) as usize;
        [icon[i + 2], icon[i + 1], icon[i], icon[i + 3]]
    };
    assert_eq!(at(0, 0)[3], 0, "the corner is outside the rounded square");
    assert_eq!(at(ICON - 1, ICON - 1)[3], 0, "the other corner too");
    assert_eq!(at(2, ICON / 2), [31, 111, 235, 255], "the square is the program's blue");
    assert_eq!(at(22, 20), [255, 255, 255, 255], "the envelope's paper is white");
    assert_eq!(at(16, 17), [31, 111, 235, 255], "the flap is cut out of the paper in the blue");
    assert!(icon.chunks(4).all(|px| px[3] == 0 || px[3] == 255), "the icon is opaque or see-through, never a blur");
    assert!(icon.chunks(4).any(|px| px[3] == 0) && icon.chunks(4).any(|px| px[3] == 255), "it has a shape and room around it");
}

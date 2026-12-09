// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Printing a message from where it is read: the pane's header and a message window's toolbar
//! both offer the button, and each prints the message in front of the owner.

use egui::PointerButton;
use egui_kittest::kittest::Queryable as _;
use serde_json::json;

use crate::people_view::testing::{self, Window};
use crate::ribbon::hit_id;

/// A message of the sample mailbox with an attachment and a body whole enough to print.
const INVOICE: u64 = 15;
/// Another message, selected while the first is being printed.
const OTHER: u64 = 13;

fn click(h: &mut Window, kind: &str, id: u64) {
    let pos = h.state().hit.rect(kind, id).unwrap_or_else(|| panic!("no {kind} {id} on screen")).center();
    h.event(egui::Event::PointerMoved(pos));
    h.step();
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE });
        h.step();
    }
    h.run_steps(3);
}

/// The messages the Print dialog that is open took to print.
fn printed(h: &Window) -> Vec<u64> {
    match h.state().dialog.as_ref() {
        Some(crate::dialogs::Dialog::Print(d)) => d.ids().to_vec(),
        other => panic!("no Print dialog open: {}", other.map(|d| d.name()).unwrap_or_default()),
    }
}

#[test]
fn the_pane_header_offers_print_for_the_message_in_view() {
    let mut h = testing::window("view.mail");
    let _ = h.state_mut().execute("ui.dismissReminder", json!({"all": true}));
    h.run_steps(3);
    h.state_mut().execute("mail.select", json!({"id": INVOICE})).unwrap();
    h.run_steps(4);
    for command in ["mail.reply", "mail.replyAll", "mail.forward", "mail.delete", "file.print"] {
        assert!(h.state().hit.rect("paneAction", hit_id(command)).is_some(), "the header holds {command}");
    }
    click(&mut h, "paneAction", hit_id("file.print"));
    assert_eq!(printed(&h), vec![INVOICE], "Print prints the message being read");
}

#[test]
fn a_message_window_prints_its_own_message_and_not_the_selection() {
    let mut h = testing::window("view.mail");
    let _ = h.state_mut().execute("ui.dismissReminder", json!({"all": true}));
    h.run_steps(3);
    h.state_mut().execute("mail.select", json!({"id": OTHER})).unwrap();
    h.run_steps(3);
    let opened = h.state_mut().run("ui.openWindow", json!({"message": INVOICE})).unwrap_or_else(|e| panic!("opening a window: {e}"));
    assert!(opened["window"].is_number(), "the message has a window of its own");
    h.run_steps(4);
    assert!(h.state().hit.rect("windowPrint", INVOICE).is_some(), "its toolbar holds Print");
    click(&mut h, "windowPrint", INVOICE);
    assert_eq!(printed(&h), vec![INVOICE], "the window prints the message it shows, not the one the list has selected");
}

#[test]
fn ctrl_p_prints_the_message_in_view_without_the_button() {
    let mut h = testing::window("view.mail");
    let _ = h.state_mut().execute("ui.dismissReminder", json!({"all": true}));
    h.run_steps(3);
    h.state_mut().execute("mail.select", json!({"id": INVOICE})).unwrap();
    h.run_steps(3);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::P);
    h.run_steps(4);
    assert_eq!(printed(&h), vec![INVOICE], "the key still does what the button does");
}

#[test]
fn a_narrow_pane_keeps_print_and_gives_the_subject_room() {
    let mut h = testing::window("view.mail");
    let _ = h.state_mut().execute("ui.dismissReminder", json!({"all": true}));
    h.set_size(egui::vec2(700.0, 700.0));
    h.run_steps(3);
    h.state_mut().execute("mail.select", json!({"id": INVOICE})).unwrap();
    h.run_steps(4);
    let print = h.state().hit.rect("paneAction", hit_id("file.print")).unwrap_or_else(|| panic!("a narrow pane does not drop Print"));
    let subject =
        h.query_all_by_label("Your October invoice is ready").next().map(|n| n.rect()).unwrap_or_else(|| panic!("the subject is still said"));
    // Upstream's #2024: when the actions would wrap the subject, the subject stands on a row of
    // its own and the actions wrap under it — never the two squeezed into one row.
    assert!(
        subject.max.y <= print.min.y || print.max.y <= subject.min.y,
        "the subject and the actions stand on rows of their own: {subject:?} against {print:?}"
    );
    click(&mut h, "paneAction", hit_id("file.print"));
    assert_eq!(printed(&h), vec![INVOICE], "the button works where it has a row of its own");
}

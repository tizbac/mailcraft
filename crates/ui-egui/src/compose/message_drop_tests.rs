// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! A message dragged from the list into the one being written: it is attached whole as an `.eml`,
//! the panel is outlined while the drag is over it, and the pointer says the drop is welcome.

use egui::{CursorIcon, PointerButton, Pos2};
use egui_kittest::Harness;
use mailcraft_engine::Session;
use mailcraft_model::sync::{FolderDelta, SyncResult};
use mailcraft_model::{Address, Body, FolderKind, Id, Message};
use serde_json::json;

use crate::{MailApp, Services};

/// Wednesday 2026-10-14 16:00 UTC.
const NOW: i64 = 1_791_993_600;

type Window = Harness<'static, MailApp>;

/// A message being written, and a message of the Inbox brought in to drag into it.
fn app() -> (MailApp, Id) {
    let mut s = Session::at(mailcraft_engine::sample::mailbox(NOW, 0), NOW, 0);
    let account = s.mailbox.accounts[0].id;
    let inbox = s.mailbox.folder_of_kind(account, FolderKind::Inbox).unwrap();
    let mail = Message {
        account,
        folder: inbox,
        uid: 501,
        message_id: "drag.into.compose@example.org".into(),
        from: Address::new("Robin Vale", "robin@example.org"),
        to: vec![Address::new("Avery Quinn", "avery@lumen.example")],
        subject: "Quarterly review".into(),
        date: NOW + 600,
        body: Body { text: "The numbers of the quarter.".into(), html: None },
        ..Default::default()
    };
    let delta = FolderDelta {
        id: Some(inbox),
        remote: "INBOX".into(),
        kind: FolderKind::Inbox,
        uid_validity: 9,
        uid_seen: 1,
        new: vec![mail],
        ..Default::default()
    };
    s.run("sync.apply", &json!({"result": SyncResult { account, folders: vec![delta], ..Default::default() }})).unwrap();
    s.run("folder.select", &json!({"id": inbox})).unwrap();
    s.run("mail.new", &json!({"to": "maya@lumen.example", "subject": "Atlas figures"})).unwrap();
    s.run("compose.set", &json!({"body": "Please look at these."})).unwrap();
    let id = s.mailbox.messages.values().find(|m| m.subject == "Quarterly review").map(|m| m.id).unwrap();
    let mut app = MailApp::new(s, Services::default());
    app.autosave = false;
    app.session.driver.set_auto_sync(false);
    (app, id)
}

fn window(app: MailApp) -> Window {
    let mut harness = Harness::builder().with_accessibility_check(false).allow_missing_glyphs().with_size(egui::vec2(1280.0, 800.0)).build_ui_state(
        |ui, app: &mut MailApp| {
            let ctx = ui.ctx().clone();
            app.logic(&ctx);
            app.ui(ui);
        },
        app,
    );
    harness.run_steps(3);
    harness
}

/// Inside the message being written: the Pop Out button, in the panel that takes a drop.
fn writing(harness: &Window) -> Pos2 {
    harness.state().hit.rect("composePopOut", 0).unwrap().center()
}

/// The row of message `id` pressed and moved to `to` a step a frame, still held.
fn drag_to(harness: &mut Window, id: Id, to: Pos2) {
    let start = harness.state().hit.rect("message", id).unwrap().center();
    harness.event(egui::Event::PointerMoved(start));
    harness.step();
    harness.event(egui::Event::PointerButton { pos: start, button: PointerButton::Primary, pressed: true, modifiers: egui::Modifiers::NONE });
    harness.step();
    for k in 1..=8 {
        harness.event(egui::Event::PointerMoved(start + (to - start) * (k as f32 / 8.0)));
        harness.step();
    }
}

fn let_go(harness: &mut Window, at: Pos2) {
    harness.event(egui::Event::PointerButton { pos: at, button: PointerButton::Primary, pressed: false, modifiers: egui::Modifiers::NONE });
    harness.run_steps(3);
}

#[test]
fn a_message_dragged_over_the_one_being_written_is_outlined_as_a_place_it_goes() {
    let (app, id) = app();
    let mut h = window(app);
    let at = writing(&h);
    drag_to(&mut h, id, at);
    assert!(h.state().hit.rect("composeDrop", 0).is_some(), "the message being written takes the drag");
    assert_ne!(h.output().platform_output.cursor_icon, CursorIcon::NotAllowed, "the pointer says a drop is welcome here");
    assert!(h.state().session.compose.as_ref().unwrap().attachments.is_empty(), "held over it, not yet let go");
}

#[test]
fn let_go_over_the_message_being_written_attaches_it_whole() {
    let (app, id) = app();
    let mut h = window(app);
    let at = writing(&h);
    drag_to(&mut h, id, at);
    let_go(&mut h, at);
    let c = h.state().session.compose.as_ref().unwrap();
    assert_eq!(c.attachments.len(), 1, "{:?}", c.attachments);
    assert_eq!(c.attachments[0].mime, "message/rfc822");
    assert!(c.attachments[0].name.ends_with(".eml"), "{}", c.attachments[0].name);
    let text = String::from_utf8_lossy(&c.attachments[0].data.to_vec()).to_string();
    assert!(text.contains("Quarterly review") && text.contains("The numbers of the quarter"), "{text}");
    // The message itself stays in the Inbox: a drag into a message doesn't move it.
    let inbox = h.state().session.mailbox.folder_of_kind(h.state().session.mailbox.accounts[0].id, FolderKind::Inbox).unwrap();
    let m = h.state().session.mailbox.message(id).unwrap();
    assert_eq!(m.folder, inbox, "the original is where it was");
    let said = h.state().status_msg.as_ref().map(|(s, _)| s.clone()).unwrap_or_default();
    assert!(said.contains("attached"), "{said}");
}

#[test]
fn a_message_let_go_outside_the_writing_panel_is_not_attached() {
    let (app, id) = app();
    let mut h = window(app);
    let row = h.state().hit.rect("message", id).unwrap().center();
    // Held over the list, where nothing takes it, and let go there.
    drag_to(&mut h, id, row + egui::vec2(0.0, 40.0));
    let_go(&mut h, row + egui::vec2(0.0, 40.0));
    assert!(h.state().session.compose.as_ref().unwrap().attachments.is_empty(), "no drop, no attachment");
}

// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Edit as New Message in a message's context menu: the message opens as a new one to write, with
//! its own text, pictures and files, and the people it went to less the owner's own; the original
//! stays where it is, unmarked.

use egui::PointerButton;
use egui_kittest::kittest::Queryable as _;
use mailcraft_model::sync::{FolderDelta, SyncResult};
use mailcraft_model::{Attachment, Body, FolderKind, Id, Importance, Message};
use serde_json::json;

use crate::people_view::testing;

/// Wednesday 2026-10-14 16:00 UTC.
const NOW: i64 = 1_791_993_600;

/// A message brought into the Inbox of the window's account, newest of the list, and its id.
fn mail_in(w: &mut testing::Window, subject: &str, m: Message) -> Id {
    let account = w.state().session.mailbox.accounts[0].id;
    let inbox = w.state().session.mailbox.folder_of_kind(account, FolderKind::Inbox).unwrap();
    w.state_mut().execute("folder.select", json!({"id": inbox})).unwrap();
    w.state_mut().execute(
        "sync.apply",
        json!({"result": SyncResult { account, folders: vec![FolderDelta { id: Some(inbox), remote: "INBOX".into(), kind: FolderKind::Inbox, uid_validity: 9, uid_seen: 1, new: vec![m], ..Default::default() }], ..Default::default() }}),
    )
    .unwrap_or_else(|e| panic!("the message {subject} came in: {e}"));
    w.run_steps(3);
    w.state_mut().session.mailbox.messages.values().find(|m| m.subject == subject).map(|m| m.id).unwrap_or(0)
}

/// The window on the sample with one message of our own in the Inbox to right-click.
fn window_with_mail() -> (testing::Window, Id) {
    let mut w = testing::window("view.mail");
    let account = w.state().session.mailbox.accounts[0].id;
    let inbox = w.state().session.mailbox.folder_of_kind(account, FolderKind::Inbox).unwrap();
    let id = mail_in(
        &mut w,
        "Atlas figures, second pass",
        Message {
            account,
            folder: inbox,
            uid: 501,
            message_id: "edit.new.menu@example.org".into(),
            from: mailcraft_model::Address::new("Robin Vale", "robin@example.org"),
            to: vec![
                mailcraft_model::Address::new("Avery Quinn", "avery@lumen.example"),
                mailcraft_model::Address::new("Kit Alden", "kit@example.org"),
            ],
            cc: vec![mailcraft_model::Address::new("Nim Sato", "nim@example.org")],
            subject: "Atlas figures, second pass".into(),
            date: NOW + 600,
            body: Body { text: "The numbers are in the file.".into(), html: Some("<p>The <b>numbers</b> are in the file.</p>".into()) },
            attachments: vec![Attachment::new("figures.csv", "text/csv", b"a,b\n1,2\n".to_vec())],
            importance: Importance::High,
            ..Default::default()
        },
    );
    (w, id)
}

#[test]
fn the_menu_writes_a_message_again_as_a_new_one() {
    let (mut w, id) = window_with_mail();
    let row = w.state().hit.rect("message", id).unwrap().center();
    testing::click(&mut w, row, PointerButton::Secondary, 1);
    w.get_by_label_contains("Edit as New Message").click();
    w.run_steps(3);
    let c = w.state().session.compose.as_ref().expect("a message to write");
    assert_eq!(c.subject, "Atlas figures, second pass");
    assert_eq!(c.mode, mailcraft_engine::ComposeMode::New, "a new message, not a reply");
    // The owner's own address is not a recipient of a message they are writing; the others are.
    let to = c.to.clone();
    assert!(to.contains("Kit Alden <kit@example.org>"), "{to}");
    assert!(!to.contains("avery@lumen.example"), "{to}");
    assert_eq!(c.cc, "Nim Sato <nim@example.org>");
    assert!(c.bcc.is_empty());
    assert!(c.body.plain().contains("The numbers are in the file."), "{}", c.body.plain());
    assert_eq!(c.attachments.len(), 1);
    assert_eq!(c.attachments[0].name, "figures.csv");
    assert_eq!(c.importance, Importance::High);
    // The original is still in the Inbox, unmarked.
    let m = w.state().session.mailbox.message(id).unwrap();
    assert!(!m.answered && !m.forwarded, "the original is not marked as answered or forwarded");
    assert_eq!(m.subject, "Atlas figures, second pass");
}

#[test]
fn a_draft_has_no_such_item_in_its_menu() {
    let mut w = testing::window("view.mail");
    let account = w.state().session.mailbox.accounts[0].id;
    let inbox = w.state().session.mailbox.folder_of_kind(account, FolderKind::Inbox).unwrap();
    let id = mail_in(
        &mut w,
        "Half written",
        Message {
            account,
            folder: inbox,
            uid: 502,
            draft: true,
            subject: "Half written".into(),
            date: NOW + 600,
            body: Body { text: "Still going.".into(), html: None },
            ..Default::default()
        },
    );
    let row = w.state().hit.rect("message", id).unwrap().center();
    testing::click(&mut w, row, PointerButton::Secondary, 1);
    assert!(w.query_by_label_contains("Open Draft").is_some(), "a draft is opened to write, not copied");
    assert!(w.query_by_label_contains("Edit as New Message").is_none(), "a draft is already being written");
}

#[test]
fn the_command_opened_as_a_new_one_is_a_message_being_written() {
    let (mut w, id) = window_with_mail();
    assert!(w.state().hit.rect("message", id).is_some(), "the message is in the list");
    w.state_mut().execute("mail.select", json!({"id": id})).unwrap();
    w.run_steps(3);
    assert!(w.state().session.enabled("mail.editAsNew"), "the selected message can be opened as a new one");
    w.state_mut().execute("mail.editAsNew", json!({"id": id})).unwrap();
    w.run_steps(3);
    assert_eq!(w.state().session.compose.as_ref().unwrap().subject, "Atlas figures, second pass");
}

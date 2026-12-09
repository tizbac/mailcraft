// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Edit as New Message: a message opened as a new one to write — its subject, text, pictures and
//! files, and the people it was addressed to less the owner's own — while the original stays as it
//! is and nothing goes until Send.

use mailcraft_model::{Address, Attachment, Body, FolderKind, Id, Importance, Message, NOT_DOWNLOADED};
use serde_json::json;

use crate::{ComposeMode, Session, sample};

const NOW: i64 = 1_791_993_600;
const SUBJECT: &str = "Atlas figures, second pass";

fn session() -> Session {
    Session::at(sample::mailbox(NOW, 0), NOW, 0)
}

/// A message that came in, addressed to the owner and someone else, with a file of its own.
fn received(s: &mut Session) -> Id {
    let account = s.mailbox.accounts[0].id;
    let inbox = s.mailbox.folder_of_kind(account, FolderKind::Inbox).unwrap();
    s.mailbox
        .add_message(Message {
            account,
            folder: inbox,
            message_id: "edit.new.in@example.org".into(),
            from: Address::new("Robin Vale", "robin@example.org"),
            to: vec![Address::new("Avery Quinn", "avery@lumen.example"), Address::new("Kit Alden", "kit@example.org")],
            cc: vec![Address::new("Nim Sato", "nim@example.org")],
            subject: SUBJECT.into(),
            date: NOW - 600,
            body: Body { text: "The numbers are in the file.".into(), html: Some("<p>The <b>numbers</b> are in the file.</p>".into()) },
            attachments: vec![Attachment::new("figures.csv", "text/csv", b"a,b\n1,2\n".to_vec())],
            importance: Importance::High,
            ..Default::default()
        })
        .unwrap()
}

#[test]
fn a_message_that_came_in_opens_as_a_new_one_with_what_it_had() {
    let mut s = session();
    let id = received(&mut s);
    let inbox = s.mailbox.message(id).unwrap().folder;
    let out = s.run("mail.editAsNew", &json!({"id": id})).unwrap();
    assert_eq!(out["composing"], true, "{out}");
    let c = s.compose.as_ref().unwrap();
    assert_eq!((c.mode, c.subject.as_str(), c.account, c.importance), (ComposeMode::New, SUBJECT, s.mailbox.accounts[0].id, Importance::High));
    // The owner's own address is not a recipient of a message they are writing; the others are.
    assert_eq!(c.to, "Kit Alden <kit@example.org>");
    assert_eq!(c.cc, "Nim Sato <nim@example.org>");
    assert!(c.bcc.is_empty());
    // Its text, in rich text, its file, and nothing of the original quoted under it.
    assert!(c.body.plain().contains("The numbers are in the file."), "{}", c.body.plain());
    assert!(c.quote.is_none(), "the message itself is what is written, not a quote of it");
    assert!(c.in_reply_to.is_empty() && c.references.is_empty(), "a new message threads with nothing");
    assert_eq!(c.attachments.len(), 1);
    assert_eq!(c.attachments[0].name, "figures.csv");
    // The original is untouched: not answered, not forwarded, still where it was.
    let m = s.mailbox.message(id).unwrap();
    assert_eq!((m.subject.as_str(), m.answered, m.forwarded, m.folder), (SUBJECT, false, false, inbox));
}

#[test]
fn a_message_the_owner_sent_keeps_the_people_it_went_to() {
    let mut s = session();
    let account = s.mailbox.accounts[0].id;
    let sent = s.mailbox.folder_of_kind(account, FolderKind::Sent).unwrap();
    let id = s
        .mailbox
        .add_message(Message {
            account,
            folder: sent,
            message_id: "edit.new.sent@example.org".into(),
            from: Address::new("Avery Quinn", "avery@lumen.example"),
            to: vec![Address::new("Kit Alden", "kit@example.org")],
            subject: SUBJECT.into(),
            date: NOW - 300,
            body: Body { text: "Here are the numbers.".into(), html: None },
            ..Default::default()
        })
        .unwrap();
    s.run("mail.editAsNew", &json!({"id": id})).unwrap();
    let c = s.compose.as_ref().unwrap();
    assert_eq!((c.mode, c.to.as_str()), (ComposeMode::New, "Kit Alden <kit@example.org>"));
    assert_eq!(c.from, "");
}

#[test]
fn a_draft_is_opened_to_write_rather_than_copied() {
    let mut s = session();
    let account = s.mailbox.accounts[0].id;
    let inbox = s.mailbox.folder_of_kind(account, FolderKind::Inbox).unwrap();
    let id = s
        .mailbox
        .add_message(Message {
            account,
            folder: inbox,
            draft: true,
            subject: "Half written".into(),
            date: NOW - 60,
            body: Body { text: "Still going.".into(), html: None },
            ..Default::default()
        })
        .unwrap();
    let e = s.run("mail.editAsNew", &json!({"id": id})).unwrap_err().to_string();
    assert!(e.contains("draft"), "{e}");
    assert!(s.compose.is_none());
}

#[test]
fn a_message_that_is_not_here_cannot_be_written_again() {
    let mut s = session();
    let id = received(&mut s);
    let mut m = s.mailbox.message(id).unwrap().clone();
    m.body = Body { text: "This message is too large to download: it is 61 MB on the server.".into(), html: None };
    m.attachments.clear();
    m.headers.push((NOT_DOWNLOADED.into(), "62914561".into()));
    *s.mailbox.message_mut(id).unwrap() = m;
    let e = s.run("mail.editAsNew", &json!({"id": id})).unwrap_err().to_string();
    assert!(e.contains("download"), "{e}");
    assert!(s.compose.is_none());
}

#[test]
fn one_message_or_the_selection_never_several() {
    let mut s = session();
    let id = received(&mut s);
    for params in [json!({}), json!({"id": null}), json!({"ids": [id, id]}), json!({"id": "x"}), json!({"id": 0})] {
        assert!(s.run("mail.editAsNew", &params).is_err(), "{params} is not one message");
    }
    s.run("mail.select", &json!({"id": id})).unwrap();
    s.run("mail.editAsNew", &json!({})).unwrap();
    assert_eq!(s.compose.as_ref().unwrap().subject, SUBJECT);
}

#[test]
fn a_message_opened_as_a_new_one_is_a_message_being_written() {
    let mut s = session();
    let id = received(&mut s);
    s.run("mail.editAsNew", &json!({"id": id})).unwrap();
    // The ribbon and the window act on it as on any message being written.
    s.run("compose.set", &json!({"subject": "Atlas figures, third pass"})).unwrap();
    s.run("compose.highImportance", &json!({})).unwrap();
    assert_eq!(s.compose.as_ref().unwrap().subject, "Atlas figures, third pass");
    assert!(s.enabled("compose.send"));
    assert!(!s.enabled("mail.editAsNew"), "no message is selected to edit again");
}

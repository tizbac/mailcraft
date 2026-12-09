// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Attach Message: messages dragged into the one being written, each attached whole as an `.eml`,
//! as Attach Item and Forward as Attachment attach one; two of the same subject are two files.

use mailcraft_model::{Address, Body, FolderKind, Id, Message};
use serde_json::json;

use crate::{Session, sample};

const NOW: i64 = 1_791_993_600;

fn session() -> Session {
    let mut s = Session::at(sample::mailbox(NOW, 0), NOW, 0);
    s.run("mail.new", &json!({"to": "maya@lumen.example", "subject": "Atlas"})).unwrap();
    s
}

/// A message of the sample's account in its Inbox, with `subject`.
fn mail(s: &mut Session, subject: &str) -> Id {
    let account = s.mailbox.accounts[0].id;
    let inbox = s.mailbox.folder_of_kind(account, FolderKind::Inbox).unwrap();
    s.mailbox
        .add_message(Message {
            account,
            folder: inbox,
            message_id: format!("attach.{}@example.org", subject),
            from: Address::new("Robin Vale", "robin@example.org"),
            to: vec![Address::new("Avery Quinn", "avery@lumen.example")],
            subject: subject.into(),
            date: NOW - 60,
            body: Body { text: format!("The text of {subject}"), html: None },
            ..Default::default()
        })
        .unwrap()
}

#[test]
fn messages_dragged_in_are_attached_whole_as_eml_files() {
    let mut s = session();
    let one = mail(&mut s, "Quarterly review");
    let two = mail(&mut s, "Atlas figures");
    let out = s.run("compose.attachMessage", &json!({"ids": [one, two]})).unwrap();
    assert_eq!(out["attached"], 2, "{out}");
    let c = s.compose.as_ref().unwrap();
    assert_eq!(c.attachments.len(), 2);
    assert!(c.attachments.iter().all(|a| a.mime == "message/rfc822"), "{:?}", c.attachments);
    assert!(c.attachments[0].name.ends_with(".eml") && c.attachments[1].name.ends_with(".eml"));
    // Each is the message whole: its subject and its text are in the file.
    let text = String::from_utf8_lossy(&c.attachments[1].data.to_vec()).to_string();
    assert!(text.contains("Atlas figures") && text.contains("The text of Atlas figures"), "{text}");
}

#[test]
fn two_messages_of_one_subject_are_two_files_of_different_names() {
    let mut s = session();
    let one = mail(&mut s, "Same subject");
    let two = mail(&mut s, "Same subject");
    s.run("compose.attachMessage", &json!({"ids": [one, two]})).unwrap();
    let names: Vec<String> = s.compose.as_ref().unwrap().attachments.iter().map(|a| a.name.clone()).collect();
    assert_eq!(names.len(), 2);
    assert_ne!(names[0], names[1], "{names:?}");
}

#[test]
fn one_message_may_be_named_by_id_and_the_selection_by_nothing() {
    let mut s = session();
    let one = mail(&mut s, "Selected mail");
    s.run("mail.select", &json!({"id": one})).unwrap();
    s.run("compose.attachMessage", &json!({})).unwrap();
    assert_eq!(s.compose.as_ref().unwrap().attachments.len(), 1);
    s.run("compose.attachMessage", &json!({"id": one})).unwrap();
    assert_eq!(s.compose.as_ref().unwrap().attachments.len(), 2);
}

#[test]
fn nothing_is_attached_when_one_of_the_messages_can_not_go() {
    let mut s = session();
    let one = mail(&mut s, "Good mail");
    for params in [json!({"ids": [one, 0]}), json!({"ids": [one, 999_999]}), json!({"id": null}), json!({"ids": []})] {
        assert!(s.run("compose.attachMessage", &params).is_err(), "{params}");
    }
    assert!(s.compose.as_ref().unwrap().attachments.is_empty(), "a refused attach leaves nothing behind");
}

#[test]
fn more_than_twenty_messages_in_one_go_are_refused() {
    let mut s = session();
    let ids: Vec<Id> = (0..25).map(|n| mail(&mut s, &format!("Mail {n}"))).collect();
    let e = s.run("compose.attachMessage", &json!({"ids": ids})).unwrap_err().to_string();
    assert!(e.contains("20"), "{e}");
    assert!(s.compose.as_ref().unwrap().attachments.is_empty());
}

#[test]
fn with_no_message_being_written_there_is_nothing_to_attach_to() {
    let mut s = Session::at(sample::mailbox(NOW, 0), NOW, 0);
    let one = mail(&mut s, "No compose open");
    assert!(s.run("compose.attachMessage", &json!({"id": one})).is_err());
}

// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! A folder the owner makes in an IMAP account is asked of the server with the next
//! Send/Receive, beside the Inbox when it is at the account's top level, and not only when a
//! message is moved into it. Every message here is invented.

use mailcraft_model::sync::{FolderDelta, SyncRequest, SyncResult};
use mailcraft_model::{FolderKind, Id, Message};
use serde_json::json;

use crate::Session;
use crate::cmd::account::{apply_sync, folders_to_make, sync_request};

const NOW: i64 = 1_791_993_600;

/// An IMAP account read once: One and Two in its Inbox (UIDVALIDITY 7), and the server's own
/// Archive.
fn setup() -> (Session, Id, Id) {
    let mut s = Session::at(crate::sample::mailbox(NOW, 0), NOW, 0);
    let servers = json!({"email": "avery@mail.example", "incoming": {"host": "imap.mail.example"}, "outgoing": {"host": "smtp.mail.example"}});
    let a = s.run("account.add", &servers).unwrap()["id"].as_u64().unwrap();
    let first = SyncResult {
        account: a,
        folders: vec![
            FolderDelta {
                complete: true,
                remote: "INBOX".into(),
                kind: FolderKind::Inbox,
                uid_validity: 7,
                uid_seen: 2,
                new: vec![
                    Message { uid: 1, subject: "One".into(), date: 101, ..Default::default() },
                    Message { uid: 2, subject: "Two".into(), date: 102, ..Default::default() },
                ],
                ..Default::default()
            },
            FolderDelta { complete: true, remote: "Archive".into(), kind: FolderKind::Archive, uid_validity: 8, ..Default::default() },
        ],
        ..Default::default()
    };
    apply_sync(&mut s, first).unwrap();
    let inbox = s.mailbox.folder_of_kind(a, FolderKind::Inbox).unwrap();
    (s, a, inbox)
}

fn new(s: &mut Session, name: &str, parent: Option<Id>, account: Id) -> Id {
    s.run("folder.new", &json!({"name": name, "parent": parent, "account": account})).unwrap()["id"].as_u64().unwrap()
}

fn asked(s: &Session, account: Id) -> SyncRequest {
    sync_request(s, account).unwrap_or_else(|e| panic!("{e}"))
}

#[test]
fn a_folder_made_here_is_asked_of_the_server() {
    let (mut s, a, inbox) = setup();
    // Nothing the owner made yet: nothing to ask for.
    assert!(asked(&s, a).make_folders.is_empty(), "the server's own folders are not asked for");

    // At the account's top level: beside the Inbox, at the top of the server's tree.
    let receipts = new(&mut s, "Receipts", None, a);
    let req = asked(&s, a);
    assert_eq!(req.make_folders, vec![mailcraft_model::sync::MakeFolder { folder: receipts, to: String::new(), create: vec!["Receipts".into()] }]);
    assert_eq!(folders_to_make(&s, a), 1, "it counts as something waiting to go up");

    // Inside a folder the server has: below that folder.
    let apollo = new(&mut s, "Apollo", Some(inbox), a);
    let req = asked(&s, a);
    assert_eq!(
        req.make_folders,
        vec![
            mailcraft_model::sync::MakeFolder { folder: receipts, to: String::new(), create: vec!["Receipts".into()] },
            mailcraft_model::sync::MakeFolder { folder: apollo, to: "INBOX".into(), create: vec!["Apollo".into()] },
        ]
    );

    // And inside one that only exists here: the parent first, then the child below it.
    let deep = new(&mut s, "2026", Some(receipts), a);
    let req = asked(&s, a);
    assert_eq!(
        req.make_folders,
        vec![
            mailcraft_model::sync::MakeFolder { folder: receipts, to: String::new(), create: vec!["Receipts".into()] },
            mailcraft_model::sync::MakeFolder { folder: apollo, to: "INBOX".into(), create: vec!["Apollo".into()] },
            mailcraft_model::sync::MakeFolder { folder: deep, to: String::new(), create: vec!["Receipts".into(), "2026".into()] },
        ],
        "a mailbox is made below one the server has"
    );
}

#[test]
fn the_server_s_own_folders_and_the_outbox_are_not_asked_for() {
    let (mut s, a, _) = setup();
    for kind in [FolderKind::Drafts, FolderKind::Sent, FolderKind::Deleted, FolderKind::Junk, FolderKind::Outbox] {
        let id = s.mailbox.folder_of_kind(a, kind).unwrap();
        assert!(s.mailbox.folder(id).unwrap().remote.is_empty(), "{kind:?} has no mailbox yet");
    }
    let req = asked(&s, a);
    let ids: Vec<Id> = req.make_folders.iter().map(|m| m.folder).collect();
    assert!(ids.is_empty(), "{ids:?} asks for the account's own folders");
}

#[test]
fn a_folder_inside_one_the_server_has_yet_to_have_is_left_to_its_first_message() {
    // The name of a folder the account's own server hasn't been asked for yet isn't known: the
    // move that puts mail in it makes it, as it always did.
    let (mut s, a, _) = setup();
    let archive = s.mailbox.folder_of_kind(a, FolderKind::Archive).unwrap();
    s.mailbox.folder_mut(archive).unwrap().remote = String::new();
    let inside = new(&mut s, "2026", Some(archive), a);
    assert!(asked(&s, a).make_folders.iter().all(|m| m.folder != inside), "nothing is asked for a folder whose place is not known");
}

#[test]
fn the_server_s_answer_ties_the_folder_to_its_mailbox() {
    let (mut s, a, _) = setup();
    let receipts = new(&mut s, "Receipts", None, a);
    let req = asked(&s, a);
    assert_eq!(req.make_folders.len(), 1);
    apply_sync(
        &mut s,
        SyncResult {
            account: a,
            created: vec![mailcraft_model::sync::Created { folder: receipts, remote: "Receipts".into() }],
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(s.mailbox.folder(receipts).unwrap().remote, "Receipts");
    assert!(asked(&s, a).make_folders.is_empty(), "the server has it now: nothing to ask again");
    assert_eq!(folders_to_make(&s, a), 0);
}

#[test]
fn a_folder_of_an_account_with_no_server_is_never_asked_for() {
    let (mut s, _, _) = setup();
    let local = s.run("account.add", &json!({"email": "on.this.computer@example.org", "kind": "local"})).unwrap()["id"].as_u64().unwrap();
    let made = new(&mut s, "Scratch", None, local);
    assert!(sync_request(&s, local).is_err(), "a local account has no server to ask");
    assert!(s.mailbox.folder(made).unwrap().remote.is_empty());
}

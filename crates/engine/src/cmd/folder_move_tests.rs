// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! A folder the owner moves or renames in an IMAP account has its mailbox moved on the server
//! with the next Send/Receive, taking the mail and the folders below it with it, and the folders
//! here follow the paths the server gives them. Every message here is invented.

use mailcraft_model::sync::{FolderDelta, ListedFolder, MoveFolder, Renamed, SyncRequest, SyncResult};
use mailcraft_model::{FolderKind, Id, Message};
use serde_json::json;

use crate::Session;
use crate::cmd::account::{apply_sync, folders_to_move, sync_request};

const NOW: i64 = 1_791_993_600;

/// An IMAP account read once: One and Two in its Inbox, and the server's own folders `Projects`
/// and `Projects/Apollo`, with `Projects/Apollo/2024` below the latter.
fn setup() -> (Session, Id, Id) {
    let mut s = Session::at(crate::sample::mailbox(NOW, 0), NOW, 0);
    let servers = json!({"email": "avery@mail.example", "incoming": {"host": "imap.mail.example"}, "outgoing": {"host": "smtp.mail.example"}});
    let a = s.run("account.add", &servers).unwrap()["id"].as_u64().unwrap();
    let first = SyncResult {
        account: a,
        listed: vec![
            ListedFolder { remote: "INBOX".into(), kind: FolderKind::Inbox, parent: String::new(), name: "INBOX".into(), holds_only: false },
            ListedFolder { remote: "Projects".into(), kind: FolderKind::Custom, parent: String::new(), name: "Projects".into(), holds_only: false },
            ListedFolder {
                remote: "Projects/Apollo".into(),
                kind: FolderKind::Custom,
                parent: "Projects".into(),
                name: "Apollo".into(),
                holds_only: false,
            },
            ListedFolder {
                remote: "Projects/Apollo/2024".into(),
                kind: FolderKind::Custom,
                parent: "Projects/Apollo".into(),
                name: "2024".into(),
                holds_only: false,
            },
        ],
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
            FolderDelta { complete: true, remote: "Projects".into(), kind: FolderKind::Custom, uid_validity: 8, ..Default::default() },
            FolderDelta {
                complete: true,
                remote: "Projects/Apollo".into(),
                kind: FolderKind::Custom,
                uid_validity: 9,
                uid_seen: 1,
                ..Default::default()
            },
            FolderDelta { complete: true, remote: "Projects/Apollo/2024".into(), kind: FolderKind::Custom, uid_validity: 10, ..Default::default() },
        ],
        ..Default::default()
    };
    apply_sync(&mut s, first).unwrap();
    let inbox = s.mailbox.folder_of_kind(a, FolderKind::Inbox).unwrap();
    (s, a, inbox)
}

fn remote_of(s: &Session, remote: &str) -> Id {
    s.mailbox.folders.iter().find(|f| f.remote == remote).unwrap_or_else(|| panic!("no folder here follows {remote:?}")).id
}

fn asked(s: &Session, account: Id) -> SyncRequest {
    sync_request(s, account).unwrap_or_else(|e| panic!("{e}"))
}

#[test]
fn a_folder_moved_here_is_asked_of_the_server() {
    let (mut s, a, _) = setup();
    // Nothing moved yet: nothing to ask.
    assert!(asked(&s, a).move_folders.is_empty(), "the server's own folders are not asked about");

    // `Projects/Apollo` to the account's top level: the mailbox is renamed to sit beside the Inbox.
    let apollo = remote_of(&s, "Projects/Apollo");
    s.run("folder.move", &json!({"id": apollo, "parent": null})).unwrap();
    assert!(s.mailbox.folder(apollo).unwrap().moved_here, "the move waits for the server");
    assert_eq!(
        asked(&s, a).move_folders,
        vec![MoveFolder { folder: apollo, from: "Projects/Apollo".into(), to: String::new(), create: vec!["Apollo".into()] }]
    );
    assert_eq!(folders_to_move(&s.mailbox, a).len(), 1, "it counts as something waiting to go up");

    // The folders below it are not asked for on their own: the server takes them with it.
    let deep = remote_of(&s, "Projects/Apollo/2024");
    assert!(!s.mailbox.folder(deep).unwrap().moved_here);

    // And into another folder the server has: below that one.
    let (mut s, a, inbox) = setup();
    let apollo = remote_of(&s, "Projects/Apollo");
    s.run("folder.move", &json!({"id": apollo, "parent": inbox})).unwrap();
    assert_eq!(
        asked(&s, a).move_folders,
        vec![MoveFolder { folder: apollo, from: "Projects/Apollo".into(), to: "INBOX".into(), create: vec!["Apollo".into()] }]
    );
}

#[test]
fn a_folder_renamed_here_is_asked_with_its_new_name() {
    let (mut s, a, _) = setup();
    let apollo = remote_of(&s, "Projects/Apollo");
    s.run("folder.rename", &json!({"id": apollo, "name": "Mission"})).unwrap();
    assert_eq!(
        asked(&s, a).move_folders,
        vec![MoveFolder { folder: apollo, from: "Projects/Apollo".into(), to: "Projects".into(), create: vec!["Mission".into()] }]
    );
    // A label the server's listing gave a folder is not a name the owner chose: the mailbox keeps
    // the last part of its path rather than being renamed after the label.
    let (mut s, a, _) = setup();
    let apollo = remote_of(&s, "Projects/Apollo");
    s.mailbox.folder_mut(apollo).unwrap().name = "Projects › Apollo".into();
    s.mailbox.folder_mut(apollo).unwrap().moved_here = true;
    assert_eq!(
        asked(&s, a).move_folders,
        vec![MoveFolder { folder: apollo, from: "Projects/Apollo".into(), to: "Projects".into(), create: vec!["Apollo".into()] }]
    );
}

#[test]
fn a_folder_that_only_exists_here_is_left_to_its_mailbox_being_made_where_it_belongs() {
    let (mut s, a, inbox) = setup();
    let made = s.run("folder.new", &json!({"name": "Receipts", "parent": null, "account": a})).unwrap()["id"].as_u64().unwrap();
    let moved = s.run("folder.move", &json!({"id": made, "parent": inbox})).unwrap()["id"].as_u64().unwrap();
    let req = asked(&s, a);
    assert!(req.move_folders.is_empty(), "the server has no mailbox of it to move");
    assert_eq!(req.make_folders, vec![mailcraft_model::sync::MakeFolder { folder: moved, to: "INBOX".into(), create: vec!["Receipts".into()] }]);
}

#[test]
fn the_shallowest_move_is_asked_first() {
    let (mut s, a, _) = setup();
    let projects = remote_of(&s, "Projects");
    let apollo = remote_of(&s, "Projects/Apollo");
    // Both are moved here in the same run: the parent goes first, and the child is then looked
    // for where its mailbox came along to.
    s.run("folder.rename", &json!({"id": apollo, "name": "Mission"})).unwrap();
    s.run("folder.rename", &json!({"id": projects, "name": "Work"})).unwrap();
    let asked = asked(&s, a).move_folders;
    assert_eq!(asked.iter().map(|m| m.folder).collect::<Vec<_>>(), [projects, apollo], "the parent is moved before the folder below it");
    assert_eq!(asked[1].from, "Projects/Apollo");
}

#[test]
fn the_server_s_answer_ties_the_folder_and_what_is_below_it_to_the_new_paths() {
    let (mut s, a, _) = setup();
    let apollo = remote_of(&s, "Projects/Apollo");
    let deep = remote_of(&s, "Projects/Apollo/2024");
    s.run("folder.move", &json!({"id": apollo, "parent": null})).unwrap();
    apply_sync(
        &mut s,
        SyncResult {
            account: a,
            renamed: vec![Renamed { folder: apollo, from: "Projects/Apollo".into(), remote: "Apollo".into() }],
            moved_paths: vec![Renamed { folder: deep, from: "Projects/Apollo/2024".into(), remote: "Apollo/2024".into() }],
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(s.mailbox.folder(apollo).unwrap().remote, "Apollo");
    assert!(!s.mailbox.folder(apollo).unwrap().moved_here, "the server took it: nothing more to wait for");
    assert_eq!(s.mailbox.folder(deep).unwrap().remote, "Apollo/2024", "the folder below came along with it");
    assert!(asked(&s, a).move_folders.is_empty(), "nothing is asked again");
}

#[test]
fn a_move_the_server_won_t_take_waits_for_the_next_run() {
    let (mut s, a, _) = setup();
    let apollo = remote_of(&s, "Projects/Apollo");
    s.run("folder.move", &json!({"id": apollo, "parent": null})).unwrap();
    apply_sync(&mut s, SyncResult { account: a, errors: vec!["the server said no".into()], ..Default::default() }).unwrap();
    assert_eq!(s.mailbox.folder(apollo).unwrap().remote, "Projects/Apollo", "it stays where the server has it");
    assert!(s.mailbox.folder(apollo).unwrap().moved_here, "it is asked again next run");
    assert_eq!(folders_to_move(&s.mailbox, a).len(), 1);
}

#[test]
fn a_folder_moved_here_is_not_put_back_by_the_server_s_listing_of_where_it_was() {
    let (mut s, a, _) = setup();
    let apollo = remote_of(&s, "Projects/Apollo");
    s.run("folder.move", &json!({"id": apollo, "parent": null})).unwrap();
    // The run lists the tree before the mailbox is moved: that listing must not put the folder
    // back under the folder it left, or name it after the label the server gives it.
    apply_sync(
        &mut s,
        SyncResult {
            account: a,
            listed: vec![
                ListedFolder { remote: "INBOX".into(), kind: FolderKind::Inbox, parent: String::new(), name: "INBOX".into(), holds_only: false },
                ListedFolder {
                    remote: "Projects".into(),
                    kind: FolderKind::Custom,
                    parent: String::new(),
                    name: "Projects".into(),
                    holds_only: false,
                },
                ListedFolder {
                    remote: "Projects/Apollo".into(),
                    kind: FolderKind::Custom,
                    parent: "Projects".into(),
                    name: "Apollo".into(),
                    holds_only: false,
                },
            ],
            ..Default::default()
        },
    )
    .unwrap();
    let f = s.mailbox.folder(apollo).unwrap();
    assert!(f.parent.is_none(), "the move the server hasn't taken yet is kept");
    assert_eq!(f.remote, "Projects/Apollo", "it still waits for its mailbox to move");
    assert_eq!(asked(&s, a).move_folders.len(), 1, "and it is still asked");
}

#[test]
fn a_folder_of_a_server_that_keeps_its_own_folders_is_never_asked_to_move() {
    let (mut s, _, _) = setup();
    let local = s.run("account.add", &json!({"email": "on.this.computer@example.org", "kind": "local"})).unwrap()["id"].as_u64().unwrap();
    let made = s.run("folder.new", &json!({"name": "Scratch", "parent": null, "account": local})).unwrap()["id"].as_u64().unwrap();
    s.run("folder.move", &json!({"id": made, "parent": null})).unwrap();
    assert!(!s.mailbox.folder(made).unwrap().moved_here, "a folder with no mailbox has nothing to move");
    assert!(sync_request(&s, local).is_err(), "a local account has no server to ask");
}

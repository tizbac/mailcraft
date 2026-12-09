// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Mail down against the strict stand-in (#252, E6): the first download, a delta, a lost sync
//! state, a busy server, hostile answers, a refused sign-in, and a message fetched whole.

use std::future::{Future, ready};
use std::sync::atomic::AtomicBool;

use mailcraft_model::FolderKind;
use mailcraft_model::sync::{EwsFetchRequest, EwsFolderState, EwsMailRequest, EwsMailResult, EwsScope, UnreadWhy};

use crate::standin::{AUTHORIZATION, Hostile, StandIn, block_on};
use crate::*;

const URL: &str = "https://mail.example.org/EWS/Exchange.asmx";

fn client() -> Client {
    Client::new(URL, Secret::new(AUTHORIZATION)).unwrap()
}

fn request() -> EwsMailRequest {
    EwsMailRequest { email: "ada@example.org".into(), url: URL.into(), list_folders: true, ..Default::default() }
}

/// Runs the request to its end: every piece, in order, and the waits asked for.
fn run(standin: &StandIn, request: &EwsMailRequest) -> (Vec<EwsMailResult>, Vec<u32>) {
    run_as(&client(), standin, request)
}

fn run_as<E: HttpExchange>(client: &Client, exchange: &E, request: &EwsMailRequest) -> (Vec<EwsMailResult>, Vec<u32>) {
    let (mut pieces, mut waits) = (Vec::new(), Vec::new());
    let cancel = AtomicBool::new(false);
    block_on(sync_mail(
        client,
        exchange,
        request,
        &cancel,
        &mut |ms| {
            waits.push(ms);
            true
        },
        &mut |piece| pieces.push(piece),
    ))
    .unwrap();
    (pieces, waits)
}

fn subjects(pieces: &[EwsMailResult]) -> Vec<String> {
    pieces.iter().flat_map(|p| &p.pages).flat_map(|page| &page.messages).map(|m| m.subject.clone()).collect()
}

fn last(pieces: &[EwsMailResult]) -> &EwsMailResult {
    pieces.last().unwrap()
}

#[test]
fn the_first_run_lists_the_folders_and_downloads_the_inbox_in_pages() {
    let standin = StandIn::new();
    {
        let mut s = standin.state();
        for n in 0..1300 {
            s.deliver("inbox", &format!("Mail {n:03}"), n % 2 == 0);
        }
    }
    let (pieces, _) = run(&standin, &request());
    let folders = pieces.iter().find_map(|p| p.folders.as_ref()).unwrap();
    assert!(folders.afresh, "a first read of the folders is every folder");
    let kinds: Vec<FolderKind> = folders.changed.iter().map(|f| f.kind).collect();
    for kind in [FolderKind::Inbox, FolderKind::Drafts, FolderKind::Sent, FolderKind::Deleted, FolderKind::Junk] {
        assert!(kinds.contains(&kind), "{kind:?}");
    }
    // (The calendar is not a mail folder: left out.)
    assert!(folders.changed.iter().all(|f| f.name != "Calendar"));
    assert!(folders.changed.iter().all(|f| f.parent.is_empty()), "folders at the top have no parent here");
    assert!(!pieces.iter().find_map(|p| (!p.hierarchy.is_empty()).then(|| p.hierarchy.clone())).unwrap().is_empty());
    // 1,300 messages, 512 to a page.
    let inbox_pages: Vec<_> = pieces.iter().flat_map(|p| &p.pages).filter(|page| page.messages.len() > 1).collect();
    assert_eq!(inbox_pages.iter().map(|p| p.messages.len()).collect::<Vec<_>>(), vec![512, 512, 276]);
    assert!(inbox_pages[0].afresh && !inbox_pages[1].afresh, "only the first page begins a fresh read");
    assert_eq!(inbox_pages.iter().map(|p| p.last).collect::<Vec<_>>(), vec![false, false, true]);
    let first = &inbox_pages[0].messages[0];
    assert_eq!((first.subject.as_str(), first.to.len(), first.from.email.as_str()), ("Mail 000", 1, "zoe@example.org"));
    assert_eq!(first.preview, "Hello about Mail 000.");
    assert!(first.received > 0 && first.sent > 0 && first.server.size > 0 && !first.server.change_key.is_empty());
    assert!(first.message_id.ends_with("@example.org") && !first.message_id.starts_with('<'));
    assert!(last(&pieces).whole && !last(&pieces).partial && last(&pieces).errors.is_empty());
    // Each page comes with the state to go on from.
    assert!(pieces.iter().filter(|p| !p.pages.is_empty()).all(|p| p.pages.len() == 1 && !p.pages[0].state.is_empty()));
}

/// A server that answers every page of a folder it is catching up on with the read states it
/// already sent (Grommunio, #252): the pages are taken in rather than refused, so the folder is
/// not left stuck, and every item's read state comes through.
#[test]
fn a_folder_whose_read_states_come_back_page_after_page_is_not_stuck() {
    let standin = StandIn::new();
    let ids: Vec<String> = {
        let mut s = standin.state();
        (0..21_000).map(|n| s.deliver("inbox", &format!("Bulk read {n}"), false)).collect()
    };
    let (first, _) = run(&standin, &request());
    {
        let mut s = standin.state();
        s.repeats_read_flags = true;
        for id in &ids {
            s.set_read(id, true);
        }
    }
    let hierarchy = first.iter().find_map(|p| (!p.hierarchy.is_empty()).then(|| p.hierarchy.clone())).unwrap();
    let (pieces, _) = run(&standin, &EwsMailRequest { hierarchy, states: states_of(&first), ..request() });
    assert!(pieces.iter().all(|p| p.blocked.is_empty() && p.unreadable.is_empty()), "a page of read states is not a page that can't be taken in");
    assert!(last(&pieces).whole && last(&pieces).errors.is_empty(), "the run ends whole");
    let pages: Vec<usize> = pieces.iter().flat_map(|p| &p.pages).map(|page| page.read.len()).collect();
    assert!(pages.iter().all(|n| *n <= mailcraft_model::sync::MAX_EWS_PAGE_READ), "no page hands on more read states than the model takes in");
    // (Every page is taken whole, however long: nothing the server sent is dropped, and every
    // item's read state arrives in the run.)
    let seen: std::collections::HashSet<String> =
        pieces.iter().flat_map(|p| &p.pages).flat_map(|page| page.read.iter().map(|r| r.id.clone())).collect();
    assert!(ids.iter().all(|id| seen.contains(id)), "every item's read state came through the run");
}

/// A server that leaves a folder's class out of the listing unless it is asked for (Grommunio's
/// Default shape does): folders of other kinds were taken for folders of mail (E8).
#[test]
fn a_server_that_gives_no_class_unless_asked_still_has_its_other_folders_left_out() {
    let standin = StandIn::new();
    {
        let mut s = standin.state();
        s.class_only_when_asked = true;
        let top = s.folders.iter().find(|f| f.distinguished == "msgfolderroot").unwrap().id.clone();
        for (n, (name, class)) in [
            ("Journal", "IPF.Journal"),
            ("Notes", "IPF.StickyNote"),
            ("Tasks", "IPF.Task"),
            ("Contacts", "IPF.Contact"),
            ("Settings", "IPF.Configuration"),
            ("Projects", "IPF.Note"),
        ]
        .into_iter()
        .enumerate()
        {
            let folder = crate::standin::Folder {
                distinguished: String::new(),
                id: format!("AAMkAGV4YW1wbGUtb3JnL2V3cy1zdGFuZC1pbgAuAAAAAACq{:06}+Tk/Zm9sZGVyLWlkAAA=", 200 + n),
                name: name.into(),
                total: 0,
                unread: 0,
                parent: top.clone(),
                class: class.into(),
            };
            s.folders.push(folder);
        }
    }
    let (pieces, _) = run(&standin, &request());
    let folders = pieces.iter().find_map(|p| p.folders.as_ref()).unwrap();
    let names: Vec<&str> = folders.changed.iter().map(|f| f.name.as_str()).collect();
    assert!(names.contains(&"Projects") && names.contains(&"Inbox"), "{names:?}");
    for other in ["Journal", "Notes", "Tasks", "Contacts", "Settings", "Calendar"] {
        assert!(!names.contains(&other), "{other} is no folder of mail: {names:?}");
    }
}

/// Exchange leaves the folder above out of the Default shape: it is asked for by name, or every
/// folder would be at the top.
#[test]
fn folders_inside_folders_come_with_the_folder_above_them() {
    let standin = StandIn::new();
    let id_of = |n: usize| format!("AAMkAGV4YW1wbGUtb3JnL2V3cy1zdGFuZC1pbgAuAAAAAACq{n:06}+Tk/Zm9sZGVyLWlkAAA=");
    {
        let mut s = standin.state();
        let top = s.folders.iter().find(|f| f.distinguished == "msgfolderroot").unwrap().id.clone();
        for (n, name, parent) in [(300, "Projects", top.clone()), (301, "Apollo", id_of(300)), (302, "Minutes", id_of(301))] {
            let folder = crate::standin::Folder {
                distinguished: String::new(),
                id: id_of(n),
                name: name.into(),
                total: 0,
                unread: 0,
                parent,
                class: "IPF.Note".into(),
            };
            s.folders.push(folder);
        }
    }
    let (pieces, _) = run(&standin, &request());
    let folders = pieces.iter().find_map(|p| p.folders.as_ref()).unwrap();
    let parent_of = |name: &str| folders.changed.iter().find(|f| f.name == name).map(|f| f.parent.clone()).unwrap();
    assert_eq!(parent_of("Projects"), "", "a folder at the top of the mail has none");
    assert_eq!(parent_of("Inbox"), "");
    assert_eq!(parent_of("Apollo"), id_of(300));
    assert_eq!(parent_of("Minutes"), id_of(301));
}

/// A folder list read afresh that passed over a mail folder it couldn't read (here one without a
/// name) says where that folder lies (the root is the top), so that what lies there here isn't
/// taken away for not being in it; the rest of the list is whole.
#[test]
fn a_folder_list_read_afresh_past_a_mail_folder_it_could_not_read_says_where_it_lies() {
    let whole = StandIn::new();
    let (pieces, _) = run(&whole, &request());
    assert!(pieces.iter().find_map(|p| p.folders.as_ref()).unwrap().afresh, "every folder read: a whole list");

    let standin = StandIn::new();
    {
        let mut s = standin.state();
        let top = s.folders.iter().find(|f| f.distinguished == "msgfolderroot").unwrap().id.clone();
        let folder = crate::standin::Folder {
            distinguished: String::new(),
            id: "AAMkAGV4YW1wbGUtb3JnL2V3cy1zdGFuZC1pbgAuAAAAAACq000400+Tk/Zm9sZGVyLWlkAAA=".into(),
            name: String::new(),
            total: 0,
            unread: 0,
            parent: top,
            class: "IPF.Note".into(),
        };
        s.folders.push(folder);
    }
    let (pieces, _) = run(&standin, &request());
    let folders = pieces.iter().find_map(|p| p.folders.as_ref()).unwrap();
    assert!(folders.afresh, "read from its start");
    assert_eq!(folders.unreadable_in, [String::new()], "at the top of the mail");
    assert!(!folders.unreadable_anywhere);
    assert!(folders.changed.iter().any(|f| f.name == "Inbox"), "the folders that could be read still come");
}

/// One inside another folder is said to lie there, by the server's id of that folder.
#[test]
fn a_mail_folder_that_could_not_be_read_inside_another_is_said_to_lie_in_it() {
    let standin = StandIn::new();
    let projects = "AAMkAGV4YW1wbGUtb3JnL2V3cy1zdGFuZC1pbgAuAAAAAACq000500+Tk/Zm9sZGVyLWlkAAA=".to_string();
    {
        let mut s = standin.state();
        let top = s.folders.iter().find(|f| f.distinguished == "msgfolderroot").unwrap().id.clone();
        for (id, name, parent) in [
            (projects.clone(), "Projects", top),
            ("AAMkAGV4YW1wbGUtb3JnL2V3cy1zdGFuZC1pbgAuAAAAAACq000501+Tk/Zm9sZGVyLWlkAAA=".to_string(), "", projects.clone()),
        ] {
            s.folders.push(crate::standin::Folder {
                distinguished: String::new(),
                id,
                name: name.into(),
                total: 0,
                unread: 0,
                parent,
                class: "IPF.Note".into(),
            });
        }
    }
    let (pieces, _) = run(&standin, &request());
    let folders = pieces.iter().find_map(|p| p.folders.as_ref()).unwrap();
    assert!(folders.afresh && !folders.unreadable_anywhere);
    assert_eq!(folders.unreadable_in, [projects]);
}

/// Several unreadable folders in the same place name that place once, and each place once.
#[test]
fn unreadable_folders_in_the_same_place_name_it_once() {
    let standin = StandIn::new();
    let projects = "AAMkAGV4YW1wbGUtb3JnL2V3cy1zdGFuZC1pbgAuAAAAAACq000600+Tk/Zm9sZGVyLWlkAAA=".to_string();
    {
        let mut s = standin.state();
        let top = s.folders.iter().find(|f| f.distinguished == "msgfolderroot").unwrap().id.clone();
        let mut add = |n: u32, name: &str, parent: String| {
            s.folders.push(crate::standin::Folder {
                distinguished: String::new(),
                id: format!("AAMkAGV4YW1wbGUtb3JnL2V3cy1zdGFuZC1pbgAuAAAAAACq{n:06}+Tk/Zm9sZGVyLWlkAAA="),
                name: name.into(),
                total: 0,
                unread: 0,
                parent,
                class: "IPF.Note".into(),
            });
        };
        add(601, "", top.clone());
        add(602, "", top.clone());
        add(603, "", projects.clone());
        add(604, "", projects.clone());
        s.folders.push(crate::standin::Folder {
            distinguished: String::new(),
            id: projects.clone(),
            name: "Projects".into(),
            total: 0,
            unread: 0,
            parent: top,
            class: "IPF.Note".into(),
        });
    }
    let (pieces, _) = run(&standin, &request());
    let folders = pieces.iter().find_map(|p| p.folders.as_ref()).unwrap();
    assert!(folders.afresh && !folders.unreadable_anywhere);
    let mut places = folders.unreadable_in.clone();
    places.sort();
    let mut want = vec![String::new(), projects];
    want.sort();
    assert_eq!(places, want, "the top and Projects, once each");
}

/// Where each folder goes on from, as the pages of a run say: the last of each folder.
fn states_of(pieces: &[EwsMailResult]) -> Vec<EwsFolderState> {
    let mut out: Vec<EwsFolderState> = Vec::new();
    for page in pieces.iter().flat_map(|p| &p.pages) {
        out.retain(|s| s.folder != page.folder);
        out.push(EwsFolderState { folder: page.folder.clone(), state: page.state.clone() });
    }
    out
}

#[test]
fn a_run_from_the_states_it_gave_brings_the_changes_alone() {
    let standin = StandIn::new();
    let (a, b, c) = {
        let mut s = standin.state();
        (s.deliver("inbox", "Kickoff", false), s.deliver("inbox", "Budget", false), s.deliver("inbox", "Agenda", true))
    };
    let (first, _) = run(&standin, &request());
    let hierarchy = first.iter().find_map(|p| (!p.hierarchy.is_empty()).then(|| p.hierarchy.clone())).unwrap();
    let states = states_of(&first);
    let inbox = standin.state().folder_id("inbox").unwrap();
    assert!(states.iter().any(|s| s.folder == inbox));
    {
        let mut s = standin.state();
        s.deliver("inbox", "Late", false);
        s.edit_subject(&a, "Kickoff (moved)");
        s.set_read(&b, true);
        s.remove(&c);
        s.add_folder("Projects");
    }
    let delta = EwsMailRequest { hierarchy, states, ..request() };
    let (pieces, _) = run(&standin, &delta);
    assert_eq!(subjects(&pieces), vec!["Late".to_owned(), "Kickoff (moved)".to_owned()]);
    let page = pieces.iter().flat_map(|p| &p.pages).find(|page| !page.removed.is_empty()).unwrap();
    assert_eq!((page.removed.len(), page.read.len(), page.afresh), (1, 1, false));
    assert!(page.read[0].read);
    let folders = pieces.iter().find_map(|p| p.folders.as_ref()).unwrap();
    assert!(!folders.afresh);
    assert_eq!(folders.changed.iter().map(|f| f.name.as_str()).collect::<Vec<_>>(), vec!["Projects"]);
    // The new folder is read from its start too.
    assert!(pieces.iter().flat_map(|p| &p.pages).any(|p| p.afresh && p.messages.is_empty() && p.last));
    // Nothing happened since: an empty page, and the run is whole.
    let again = EwsMailRequest {
        states: states_of(&pieces),
        hierarchy: pieces.iter().find_map(|p| (!p.hierarchy.is_empty()).then(|| p.hierarchy.clone())).unwrap(),
        ..request()
    };
    let (pieces, _) = run(&standin, &again);
    assert!(subjects(&pieces).is_empty() && last(&pieces).whole);
}

/// The server's Outbox is left out of the folder list while it holds nothing, so that the account
/// shows one Outbox, MailCraft's own (#747); with mail in it, it is listed and read like any other.
#[test]
fn the_servers_outbox_is_left_out_while_it_holds_nothing() {
    let standin = StandIn::new();
    let outbox = standin.state().folder_id("outbox").unwrap();
    let (first, _) = run(&standin, &request());
    let folders = first.iter().find_map(|p| p.folders.as_ref()).unwrap();
    assert!(folders.changed.iter().all(|f| f.id != outbox && f.name != "Outbox"), "left out of the list");
    assert!(folders.deleted.contains(&outbox), "and taken off a list that had it");
    assert_eq!(folders.left_out, vec![outbox.clone()], "as left out, not gone");
    assert!(first.iter().flat_map(|p| &p.pages).all(|page| page.folder != outbox), "with nothing in it to read");
    assert!(last(&first).whole);
    // Mail left in it (by another program): listed, at the top, and read.
    standin.state().deliver("outbox", "Stuck", false);
    let hierarchy = first.iter().find_map(|p| (!p.hierarchy.is_empty()).then(|| p.hierarchy.clone())).unwrap();
    let (pieces, _) = run(&standin, &EwsMailRequest { hierarchy, states: states_of(&first), ..request() });
    let folders = pieces.iter().find_map(|p| p.folders.as_ref()).unwrap();
    let listed = folders.changed.iter().find(|f| f.id == outbox).unwrap();
    assert_eq!((listed.name.as_str(), listed.kind, listed.parent.as_str(), listed.total), ("Outbox", FolderKind::Custom, "", 1));
    assert!(!folders.deleted.contains(&outbox) && folders.left_out.is_empty());
    assert_eq!(subjects(&pieces), vec!["Stuck".to_owned()]);
}

#[test]
fn a_state_the_server_forgot_reads_the_folder_and_the_folders_afresh() {
    let standin = StandIn::new();
    standin.state().deliver("inbox", "Kickoff", false);
    let (first, _) = run(&standin, &request());
    let hierarchy = first.iter().find_map(|p| (!p.hierarchy.is_empty()).then(|| p.hierarchy.clone())).unwrap();
    let states = states_of(&first);
    standin.state().forget_sync_states();
    let (pieces, _) = run(&standin, &EwsMailRequest { hierarchy, states, ..request() });
    assert!(pieces.iter().find_map(|p| p.folders.as_ref()).unwrap().afresh, "the folder list is read afresh");
    assert_eq!(subjects(&pieces), vec!["Kickoff".to_owned()]);
    let page = pieces.iter().flat_map(|p| &p.pages).find(|page| !page.messages.is_empty()).unwrap();
    assert!(page.afresh && page.last);
    assert!(last(&pieces).whole && last(&pieces).errors.is_empty(), "a lost state is not trouble");
}

#[test]
fn a_busy_server_is_waited_for_and_then_given_up_on() {
    let standin = StandIn::new();
    standin.state().deliver("inbox", "Kickoff", false);
    standin.state().busy = (2, 1500);
    let (pieces, waits) = run(&standin, &request());
    assert_eq!(waits, vec![1500, 1500]);
    assert_eq!(subjects(&pieces), vec!["Kickoff".to_owned()]);
    assert!(last(&pieces).whole);
    // Busy past the tries: the run ends there, with the seconds it asked for.
    standin.state().busy = (100, 4000);
    let (pieces, waits) = run(&standin, &request());
    assert_eq!(waits.len(), 3);
    assert_eq!(last(&pieces).busy_for, Some(4));
    assert!(!last(&pieces).whole);
    // Throttling as Exchange says it: a 200 answer with an inner error.
    {
        let mut s = standin.state();
        s.busy = (1, 2000);
        s.busy_inner = true;
    }
    let (pieces, waits) = run(&standin, &request());
    assert_eq!(waits, vec![2000]);
    assert!(last(&pieces).whole);
}

#[test]
fn a_wait_that_is_called_off_is_a_stopped_run() {
    let standin = StandIn::new();
    standin.state().busy = (1, 1000);
    let cancel = AtomicBool::new(false);
    let mut pieces = Vec::new();
    block_on(sync_mail(&client(), &standin, &request(), &cancel, &mut |_| false, &mut |piece| pieces.push(piece))).unwrap();
    assert!(last(&pieces).stopped && !last(&pieces).whole);
}

#[test]
fn a_server_without_the_preview_is_asked_without_it() {
    let standin = StandIn::new();
    standin.state().deliver("inbox", "Kickoff", false);
    standin.state().lacks_preview = true;
    let (pieces, _) = run(&standin, &request());
    let message = pieces.iter().flat_map(|p| &p.pages).flat_map(|page| &page.messages).next().unwrap();
    assert_eq!((message.subject.as_str(), message.preview.as_str()), ("Kickoff", ""));
    assert!(last(&pieces).whole, "what a server lacks is not trouble");
}

/// A meeting request, a response and a cancellation in the Inbox (#1457): the `Default` shape
/// gives none of their times, size, sender, importance or `Message-ID`, which are asked for by
/// name, in each shape a server may be read with.
#[test]
fn meeting_messages_come_with_their_times_sender_and_size() {
    for (server, set) in [
        ("a server with every property", (|_: &mut crate::standin::State| {}) as fn(&mut crate::standin::State)),
        ("a server without the preview", |s| s.lacks_preview = true),
        ("Exchange 2010", |s| s.exchange2010 = true),
    ] {
        let standin = StandIn::new();
        {
            let mut s = standin.state();
            set(&mut s);
            s.deliver_meeting("inbox", "Planning", "MeetingRequest");
            s.deliver_meeting("inbox", "Accepted: Planning", "MeetingResponse");
            s.deliver_meeting("inbox", "Canceled: Planning", "MeetingCancellation");
            s.items.iter_mut().for_each(|i| i.importance = "High".into());
        }
        let (pieces, _) = run(&standin, &request());
        let listed: Vec<_> = pieces.iter().flat_map(|p| &p.pages).flat_map(|page| &page.messages).collect();
        assert_eq!(listed.len(), 3, "{server}");
        for m in listed {
            let what = format!("{server}: {}", m.subject);
            assert!(m.received > 0 && m.sent > 0, "{what}: dated");
            assert_eq!((m.from.email.as_str(), m.server.importance), ("zoe@example.org", mailcraft_model::Importance::High), "{what}");
            assert!(m.server.size > 0 && m.message_id.ends_with("@example.org"), "{what}");
        }
        assert!(last(&pieces).whole && last(&pieces).errors.is_empty(), "{server}");
    }
}

#[test]
fn recipients_a_server_leaves_out_of_the_changes_are_asked_for_with_get_item() {
    // Exchange 2013 to 2019 take the recipients in the listing's shape and answer without them
    // (#1151): what was sent says who it went to all the same, first read and changed since.
    let standin = StandIn::new();
    let sent = {
        let mut s = standin.state();
        s.omits_recipients = true;
        s.deliver("inbox", "Kickoff", false);
        s.deliver("sentitems", "Sent one", true)
    };
    let (pieces, _) = run(&standin, &request());
    assert!(last(&pieces).whole, "{:?}", last(&pieces).errors);
    let messages: Vec<_> = pieces.iter().flat_map(|p| &p.pages).flat_map(|page| &page.messages).collect();
    assert_eq!(messages.len(), 2);
    for message in &messages {
        assert_eq!(message.to.iter().map(|a| a.email.as_str()).collect::<Vec<_>>(), ["ada@example.org"], "{}", message.subject);
        assert!(!message.preview.is_empty(), "the listing keeps the rest of its shape");
    }
    let asked =
        |standin: &StandIn| standin.state().requests.iter().filter(|r| r.operation == "GetItem" && r.body.contains("message:ToRecipients")).count();
    assert!(asked(&standin) > 0);
    // A change since (the subject edited elsewhere) comes without them too, and is asked again.
    standin.state().edit_subject(&sent, "Sent one (edited)");
    let before = asked(&standin);
    let hierarchy = pieces.iter().find_map(|p| (!p.hierarchy.is_empty()).then(|| p.hierarchy.clone())).unwrap();
    let (delta, _) = run(&standin, &EwsMailRequest { hierarchy, states: states_of(&pieces), ..request() });
    let changed = delta.iter().flat_map(|p| &p.pages).flat_map(|page| &page.messages).next().unwrap();
    assert_eq!((changed.subject.as_str(), changed.to.len()), ("Sent one (edited)", 1));
    assert_eq!(asked(&standin), before + 1);
}

#[test]
fn a_server_that_lists_the_recipients_is_not_asked_for_them_again() {
    let standin = StandIn::new();
    standin.state().deliver("sentitems", "Sent one", true);
    let (pieces, _) = run(&standin, &request());
    assert!(last(&pieces).whole);
    assert_eq!(pieces.iter().flat_map(|p| &p.pages).flat_map(|page| &page.messages).map(|m| m.to.len()).collect::<Vec<_>>(), [1]);
    assert!(!standin.state().requests.iter().any(|r| r.operation == "GetItem" && r.body.contains("message:ToRecipients")));
}

#[test]
fn a_refused_sign_in_ends_the_run_and_says_so() {
    let standin = StandIn::new();
    let wrong = Client::new(URL, Secret::basic("ada", "not-the-password").unwrap()).unwrap();
    let (pieces, _) = run_as(&wrong, &standin, &request());
    assert_eq!(pieces.len(), 1);
    assert!(last(&pieces).auth_refused && !last(&pieces).whole && !last(&pieces).partial);
    assert!(standin.state().requests.iter().all(|r| r.status == 401));
}

/// A transport that never gets an answer, holding a few words of what the connection said.
struct NoConnection {
    /// The transport's own words for the trouble; `None` when it has none beyond its kind.
    said: Option<&'static str>,
}

impl HttpExchange for NoConnection {
    fn exchange(&self, _: &HttpRequest) -> impl Future<Output = Result<HttpResponse, TransportError>> {
        std::future::ready(Err(TransportError::Unreachable))
    }

    fn trouble(&self) -> Option<String> {
        self.said.map(|words| words.to_owned())
    }
}

#[test]
fn a_server_that_cannot_be_reached_is_named_by_its_address_and_what_the_connection_said() {
    // Which of the owner's accounts is unreachable, and why, is told by the line a run writes: the
    // server the owner named in Account Settings, and what the connection itself reported.
    let stopped = NoConnection { said: Some("the server refused the connection") };
    let (pieces, _) = run_as(&client(), &stopped, &request());
    let lines = last(&pieces).errors.clone();
    assert_eq!(lines, ["Couldn't reach the server at mail.example.org (the server refused the connection)"], "{lines:?}");

    // A transport with no words of its own says the kind of trouble.
    let (pieces, _) = run_as(&client(), &NoConnection { said: None }, &request());
    let lines = last(&pieces).errors.clone();
    assert_eq!(lines, ["Couldn't reach the server at mail.example.org (no connection could be made to it)"], "{lines:?}");

    // The batch of messages a window downloads says the same, in the line the log reads.
    let cancel = AtomicBool::new(false);
    let got = block_on(fetch_messages(
        &client(),
        &stopped,
        &EwsFetchRequest { account: 1, email: "ada@example.org".into(), url: URL.into(), ids: vec!["A".into()], ..Default::default() },
        &cancel,
        &mut |_| true,
    ))
    .unwrap_or_default();
    let lines = got.errors.clone();
    assert!(got.offline, "the batch knows the server is not there");
    assert_eq!(
        lines,
        ["Couldn't download the messages from the server: Couldn't reach the server at mail.example.org (the server refused the connection)"],
        "{lines:?}"
    );
}

/// A transport that could not even make the account's server address into a request.
struct BadSettings;

impl HttpExchange for BadSettings {
    fn exchange(&self, _: &HttpRequest) -> impl Future<Output = Result<HttpResponse, TransportError>> {
        std::future::ready(Err(TransportError::Config))
    }
}

#[test]
fn a_server_the_settings_name_wrong_is_told_as_that_and_not_as_a_network_failure() {
    // Nothing about the network is to blame, so the line says what to look at and the run does not
    // call the account offline.
    let (pieces, _) = run_as(&client(), &BadSettings, &request());
    let lines = last(&pieces).errors.clone();
    assert_eq!(
        lines,
        ["The account's settings name a server that can't be used: mail.example.org (the address is not one a request can go to)"],
        "{lines:?}"
    );
    assert!(!last(&pieces).whole, "the run did not get anywhere with the server");

    // Where the transport has its own words for the address, they are the ones said.
    struct BadAddress {
        said: String,
    }
    impl HttpExchange for BadAddress {
        fn exchange(&self, _: &HttpRequest) -> impl Future<Output = Result<HttpResponse, TransportError>> {
            std::future::ready(Err(TransportError::Config))
        }

        fn trouble(&self) -> Option<String> {
            Some(self.said.clone())
        }
    }
    let (pieces, _) = run_as(&client(), &BadAddress { said: "the server's address is not a web address".into() }, &request());
    let lines = last(&pieces).errors.clone();
    assert_eq!(
        lines,
        ["The account's settings name a server that can't be used: mail.example.org (the server's address is not a web address)"],
        "{lines:?}"
    );
}

/// A stand-in that answers everything, except the MIME of `id`, whose answer is longer than the
/// request may read.
struct OneHuge {
    standin: StandIn,
    id: String,
}

impl HttpExchange for OneHuge {
    fn exchange(&self, request: &HttpRequest) -> impl Future<Output = Result<HttpResponse, TransportError>> {
        let asked = String::from_utf8_lossy(request.body());
        let huge = asked.contains("m:GetItem") && asked.contains(&self.id);
        ready(if huge {
            Err(TransportError::BodyTooLarge)
        } else {
            block_on(self.standin.exchange(request)).unwrap_or(Err(TransportError::Unreachable))
        })
    }
}

#[test]
fn a_message_larger_than_the_program_reads_is_passed_over_and_the_batch_goes_on() {
    let standin = StandIn::new();
    let big = standin.state().deliver("inbox", "Huge log", false);
    let small = standin.state().deliver("inbox", "Short note", false);
    let exchange = OneHuge { standin, id: big.clone() };
    let got = block_on(fetch_messages(
        &client(),
        &exchange,
        &EwsFetchRequest { account: 1, email: "ada@example.org".into(), url: URL.into(), ids: vec![big.clone(), small], ..Default::default() },
        &AtomicBool::new(false),
        &mut |_| true,
    ))
    .unwrap_or_default();
    assert_eq!(got.fetched.len(), 1, "the rest of the batch came whole");
    assert_eq!(got.too_large, [big.as_str()], "the big one waits until it is opened");
    assert_eq!(got.failed, [big], "and isn't asked for again this session");
    assert!(got.errors.is_empty(), "one message too large is not a run that stopped: {:?}", got.errors);
    assert!(!got.offline && got.busy_for.is_none(), "the server was there and answered the rest");
}

#[test]
fn a_message_of_a_hundred_megabytes_comes_whole() {
    // A server's `MimeContent` for a message of over 100 MB: base64 is a third bigger than the
    // message, so the answer weighs about 140 MB — more than an ordinary request may read, and
    // within what a request for one message whole is allowed.
    let standin = StandIn::new();
    let id = standin.state().deliver("inbox", "Huge log", false);
    let mime = "QUJDREVGR0hJSktMTU5PUFFSU1RVVldYWVowMTIzNDU2Nzg5".repeat((100 * 1024 * 1024) / 36 + 1);
    let body = crate::standin::response(
        "GetItem",
        &format!(
            "<m:GetItemResponseMessage ResponseClass=\"Success\"><m:ResponseCode>NoError</m:ResponseCode><m:Items><t:Message>\
             <t:MimeContent CharacterSet=\"UTF-8\">{mime}</t:MimeContent><t:ItemId Id=\"{id}\" ChangeKey=\"CQAAABYAAAAx\"/></t:Message></m:Items>\
             </m:GetItemResponseMessage>"
        ),
    )
    .into_bytes();
    assert!(body.len() > http::RESPONSE_LIMIT && body.len() < http::WHOLE_MESSAGE_LIMIT, "{} bytes", body.len());

    struct Hundred {
        standin: StandIn,
        id: String,
        body: Vec<u8>,
    }
    impl HttpExchange for Hundred {
        fn exchange(&self, request: &HttpRequest) -> impl Future<Output = Result<HttpResponse, TransportError>> {
            let asked = String::from_utf8_lossy(request.body());
            ready(if asked.contains("m:GetItem") && asked.contains(&self.id) {
                Ok(HttpResponse::new(200, self.body.clone()))
            } else {
                block_on(self.standin.exchange(request)).unwrap_or(Err(TransportError::Unreachable))
            })
        }
    }

    let got = block_on(fetch_messages(
        &client(),
        &Hundred { standin, id: id.clone(), body },
        &EwsFetchRequest { account: 1, email: "ada@example.org".into(), url: URL.into(), ids: vec![id], ..Default::default() },
        &AtomicBool::new(false),
        &mut |_| true,
    ))
    .unwrap_or_default();
    assert_eq!(got.fetched.len(), 1, "the big message came, not passed over");
    assert!(got.fetched[0].mime.len() >= 100 * 1024 * 1024, "{} bytes of message", got.fetched[0].mime.len());
    assert!(got.failed.is_empty() && got.too_large.is_empty() && got.errors.is_empty(), "{got:?}");
}

#[test]
fn the_inbox_pass_reads_the_inbox_alone() {
    let standin = StandIn::new();
    standin.state().deliver("inbox", "Kickoff", false);
    standin.state().deliver("sentitems", "Sent one", true);
    let (pieces, _) = run(&standin, &EwsMailRequest { inbox_pass: true, list_folders: false, ..request() });
    assert_eq!(subjects(&pieces), vec!["Kickoff".to_owned()]);
    assert!(pieces.iter().all(|p| p.folders.is_none()));
    // A light run reads the Inbox and the folders named.
    let sent = standin.state().folder_id("sentitems").unwrap();
    let (pieces, _) = run(&standin, &EwsMailRequest { scope: EwsScope::Light { also: vec![sent] }, list_folders: false, ..request() });
    assert_eq!(subjects(&pieces), vec!["Kickoff".to_owned(), "Sent one".to_owned()]);
}

#[test]
fn a_hostile_server_ends_a_run_with_a_line_and_never_a_panic() {
    for how in [
        Hostile::Dtd,
        Hostile::CutShort,
        Hostile::NotXml,
        Hostile::Deep,
        Hostile::Huge,
        Hostile::Fault,
        Hostile::TooFew,
        Hostile::BadId,
        Hostile::BadItems,
    ] {
        let standin = StandIn::new();
        standin.state().deliver("inbox", "Kickoff", false);
        standin.state().hostile = Some(how);
        let (pieces, _) = run(&standin, &request());
        let end = last(&pieces);
        assert!(!end.partial && (how == Hostile::BadItems || !end.whole), "{how:?}");
        // Whatever it brought is within what the model takes in.
        for piece in &pieces {
            if how != Hostile::BadItems {
                assert!(piece.check().is_ok(), "{how:?}");
            }
        }
        let text = format!("{:?}", end.errors);
        assert!(!text.contains("script") && !text.contains("example.org"), "{how:?}: {text}");
    }
}

#[test]
fn a_server_that_ignores_the_page_size_is_believed_when_every_change_is_readable() {
    let standin = StandIn::new();
    for n in 0..700 {
        standin.state().deliver("inbox", &format!("Mail {n}"), false);
    }
    standin.state().ignores_max = true;
    let (pieces, _) = run(&standin, &EwsMailRequest { inbox_pass: true, list_folders: false, ..request() });
    // All 700 in one page, with the state that covers them: nothing is lost.
    assert_eq!(subjects(&pieces).len(), 700);
    let pages: Vec<_> = pieces.iter().flat_map(|p| &p.pages).collect();
    assert_eq!(pages.len(), 1);
    assert!(pages[0].last && !pages[0].state.is_empty());
    assert!(last(&pieces).blocked.is_empty());
    // A page larger than one used to take in is taken whole: nothing the server sent is dropped,
    // and the folder goes on with the state that covers all of it.
    let standin = StandIn::new();
    for n in 0..2_100 {
        standin.state().deliver("inbox", &format!("Mail {n}"), false);
    }
    standin.state().ignores_max = true;
    let (pieces, _) = run(&standin, &EwsMailRequest { inbox_pass: true, list_folders: false, ..request() });
    let end = last(&pieces);
    assert_eq!(subjects(&pieces).len(), 2_100);
    assert!(end.blocked.is_empty() && end.unreadable.is_empty() && end.errors.is_empty());
    assert!(pieces.iter().flat_map(|p| &p.pages).all(|page| !page.state.is_empty()));
}

#[test]
fn a_page_with_a_change_that_cannot_be_read_gives_no_message_and_no_state_and_names_the_folder() {
    let standin = StandIn::new();
    standin.state().deliver("inbox", "Kickoff", false);
    let inbox = standin.state().folder_id("inbox").unwrap();
    standin.state().hostile = Some(Hostile::BadItems);
    let (pieces, _) = run(&standin, &EwsMailRequest { inbox_pass: true, list_folders: false, ..request() });
    assert!(subjects(&pieces).is_empty(), "an id that isn't one is no message");
    // Nothing of the page, and so no state past it: the folder is read again from where it was.
    assert!(pieces.iter().all(|p| p.pages.is_empty()), "{pieces:?}");
    // The run says which folder (by its server id; the engine says it as the owner knows it), and
    // is not the end of a run that went well.
    assert_eq!(last(&pieces).blocked, vec![inbox]);
    assert!(!last(&pieces).whole);
}

#[test]
fn a_blocked_folder_leaves_the_others_to_be_read_and_is_no_server_failing() {
    let standin = StandIn::new();
    let (bad, ids) = {
        let mut s = standin.state();
        let ids: Vec<String> = (0..4).map(|n| s.add_folder(&format!("Box {n}"))).collect();
        s.deliver("inbox", "Kickoff", false);
        for (n, id) in ids.iter().enumerate() {
            s.deliver(id, &format!("In box {n}"), false);
        }
        (ids[1].clone(), ids)
    };
    standin.state().hostile = Some(Hostile::BadItems);
    standin.state().bad_items_in = bad.clone();
    let (pieces, _) = run(&standin, &request());
    // The others were read: the Inbox and three of the four boxes.
    let mut seen = subjects(&pieces);
    seen.sort();
    assert_eq!(seen, ["In box 0", "In box 2", "In box 3", "Kickoff"]);
    assert_eq!(last(&pieces).blocked, vec![bad.clone()]);
    // Only because of that folder: no line of trouble, but the run is not a whole one.
    assert!(last(&pieces).errors.is_empty() && !last(&pieces).whole);
    // Every folder blocked (more than the folders in a row that end a run for a failing server):
    // each is named, and none ends the run.
    standin.state().bad_items_in = String::new();
    let (pieces, _) = run(&standin, &request());
    let mut blocked = last(&pieces).blocked.clone();
    blocked.sort();
    let mut expect = ids;
    expect.push(standin.state().folder_id("inbox").unwrap());
    expect.sort();
    assert_eq!(blocked, expect);
}

#[test]
fn a_folder_the_server_will_not_read_is_named_with_its_code_and_the_others_go_on() {
    let standin = StandIn::new();
    let (broken, inbox) = {
        let mut s = standin.state();
        s.deliver("inbox", "Kickoff", false);
        let broken = s.add_folder("Broken");
        s.deliver(&broken, "Stuck", false);
        (broken, s.folder_id("inbox").unwrap())
    };
    standin.state().refuse_sync = vec![broken.clone()];
    let (pieces, _) = run(&standin, &request());
    // The other folders were read: only the refused one was left out.
    assert_eq!(subjects(&pieces), ["Kickoff"]);
    // It is named by its server id (the engine says it as the owner knows it), with the server's
    // code and no line of the server's words; the run is not whole.
    let end = last(&pieces);
    assert_eq!(end.unread.len(), 1);
    assert_eq!(
        (end.unread[0].folder.as_str(), end.unread[0].code.as_str(), end.unread[0].why),
        (broken.as_str(), "ErrorInternalServerError", UnreadWhy::Code)
    );
    assert!(end.errors.is_empty(), "the engine says it, with the owner's name for the folder");
    assert!(!end.whole && !end.partial);
    // The Inbox was read before the refused folder: a failure later in the run does not make it
    // look empty.
    assert!(pieces.iter().flat_map(|p| &p.pages).any(|page| page.folder == inbox));
}

#[test]
fn a_folder_whose_answer_is_no_document_is_named_as_a_broken_answer() {
    let standin = StandIn::new();
    let (broken, _) = {
        let mut s = standin.state();
        s.deliver("inbox", "Kickoff", false);
        let broken = s.add_folder("Broken");
        s.deliver(&broken, "Stuck", false);
        (broken, s.folder_id("inbox").unwrap())
    };
    standin.state().bad_sync = vec![broken.clone()];
    let (pieces, _) = run(&standin, &request());
    // The folder is named with the kind of failure: its answer wasn't a document at all.
    let end = last(&pieces);
    assert_eq!(end.unread.len(), 1);
    assert_eq!((end.unread[0].folder.as_str(), end.unread[0].why), (broken.as_str(), UnreadWhy::Malformed));
    assert!(end.unread[0].code.is_empty());
    // The answer itself is kept for the owner, with the operation that asked and the status.
    let answer = end.unread[0].answer.as_deref().expect("the answer that couldn't be used is kept");
    assert_eq!((answer.operation.as_str(), answer.status), ("SyncFolderItems", 200));
    assert!(answer.body.contains("Sign in"), "{}", answer.body);
    assert_eq!(answer.reason, "the server's answer wasn't a document that could be read");
    // The other folders were read.
    assert_eq!(subjects(&pieces), ["Kickoff"]);
    assert!(!end.whole);
}

#[test]
fn a_broken_answer_says_which_way_it_could_not_be_used() {
    let standin = StandIn::new();
    standin.state().deliver("inbox", "Kickoff", false);
    standin.state().hostile = Some(Hostile::NotXml);
    let (pieces, _) = run(&standin, &request());
    let end = last(&pieces);
    assert!(end.errors.iter().any(|line| line.contains("wasn't a document that could be read")), "the line says which way: {:?}", end.errors);
    assert!(!end.whole);
}

#[test]
fn three_folders_in_a_row_that_the_server_will_not_read_end_the_run() {
    let standin = StandIn::new();
    let ids = {
        let mut s = standin.state();
        let ids: Vec<String> = (0..4).map(|n| s.add_folder(&format!("Box {n}"))).collect();
        s.deliver("inbox", "Kickoff", false);
        for (n, id) in ids.iter().enumerate() {
            s.deliver(id, &format!("In box {n}"), false);
        }
        ids
    };
    // The Inbox is read first, then the boxes in the order they came: the first three are refused.
    standin.state().refuse_sync = ids[..3].to_vec();
    let (pieces, _) = run(&standin, &request());
    // The Inbox came, and no box did: the run ended at the third folder in a row it couldn't read.
    assert_eq!(subjects(&pieces), ["Kickoff"]);
    assert_eq!(last(&pieces).unread.len(), 3);
    assert!(!last(&pieces).whole);
}

#[test]
fn folders_that_are_blocked_do_not_count_towards_the_folders_in_a_row_that_end_a_run() {
    let standin = StandIn::new();
    let (blocked, last_box) = {
        let mut s = standin.state();
        let ids: Vec<String> = (0..4).map(|n| s.add_folder(&format!("Box {n}"))).collect();
        s.deliver("inbox", "Kickoff", false);
        for (n, id) in ids.iter().enumerate() {
            s.deliver(id, &format!("In box {n}"), false);
        }
        // Three folders and the Inbox are blocked (more than the folders in a row that end a run).
        let mut blocked = vec![s.folder_id("inbox").unwrap()];
        blocked.extend(ids[..3].iter().cloned());
        (blocked, ids[3].clone())
    };
    assert!(blocked.len() > 3);
    standin.state().hostile = Some(Hostile::BadItems);
    standin.state().bad_items_in = blocked.join(",");
    let (pieces, _) = run(&standin, &request());
    // The folder after them is read all the same, and the run is no failing server.
    assert_eq!(subjects(&pieces), ["In box 3"], "{last_box}");
    assert_eq!(last(&pieces).blocked.len(), 4);
    assert!(last(&pieces).errors.is_empty());
}

#[test]
fn a_message_is_fetched_whole_and_the_missing_and_the_refused_are_told() {
    let standin = StandIn::new();
    let id = standin.state().deliver("inbox", "Kickoff", false);
    let fetch = EwsFetchRequest {
        email: "ada@example.org".into(),
        url: URL.into(),
        ids: vec![id.clone(), "AAMkAGV4aXN0c19ub3QA".into()],
        ..Default::default()
    };
    let cancel = AtomicBool::new(false);
    let got = block_on(fetch_messages(&client(), &standin, &fetch, &cancel, &mut |_| true)).unwrap();
    assert_eq!(got.fetched.len(), 1);
    assert_eq!(got.fetched[0].id, id);
    assert!(String::from_utf8_lossy(&got.fetched[0].mime).contains("Hello about Kickoff."));
    assert_eq!(got.missing, vec!["AAMkAGV4aXN0c19ub3QA".to_owned()]);
    assert!(got.failed.is_empty() && got.errors.is_empty());
    // Over all it is a few requests of one message each; nothing was written to the mailbox.
    assert!(standin.state().writes.is_empty());
    // A server that answers garbage: the message is one it wouldn't give, and the batch goes on.
    standin.state().hostile = Some(Hostile::NotXml);
    let got = block_on(fetch_messages(&client(), &standin, &fetch, &cancel, &mut |_| true)).unwrap();
    assert!(got.fetched.is_empty() && got.failed.len() == 2);
    // Why each couldn't be had: the answer wasn't a document, and the answer itself is kept for
    // the owner (a host writes it where they can look at it).
    assert_eq!(got.failures.len(), 2);
    assert!(got.failures.iter().all(|f| f.why == "the server's answer wasn't a document that could be read"), "{:?}", got.failures);
    assert!(got.failures.iter().all(|f| f.answer.is_some()));
}

/// A server whose answer for one message is longer than the request's limit.
struct TooBigFor<'a>(&'a StandIn, String);

impl HttpExchange for TooBigFor<'_> {
    fn exchange(&self, request: &HttpRequest) -> impl std::future::Future<Output = Result<HttpResponse, TransportError>> {
        let big = String::from_utf8_lossy(request.body()).contains(&self.1);
        let done = block_on(self.0.exchange(request)).unwrap();
        std::future::ready(if big { Err(TransportError::BodyTooLarge) } else { done })
    }
}

#[test]
fn a_message_past_the_size_limit_is_passed_over_and_the_rest_is_fetched() {
    let standin = StandIn::new();
    let big = standin.state().deliver("inbox", "Huge attachment", false);
    let small = standin.state().deliver("inbox", "Kickoff", false);
    let fetch = EwsFetchRequest { email: "ada@example.org".into(), url: URL.into(), ids: vec![big.clone(), small.clone()], ..Default::default() };
    let got = block_on(fetch_messages(&client(), &TooBigFor(&standin, big.clone()), &fetch, &AtomicBool::new(false), &mut |_| true)).unwrap();
    // The one answer past the limit is that message's own trouble: not "can't reach the server".
    assert_eq!(got.failed, vec![big]);
    assert_eq!(got.fetched.len(), 1);
    assert_eq!(got.fetched[0].id, small);
    assert!(!got.offline && got.errors.is_empty(), "{:?}", got.errors);
}

#[test]
fn a_fetch_stops_asking_once_the_batch_holds_as_much_as_it_may_and_leaves_the_rest_for_the_next() {
    let standin = StandIn::new();
    let ids: Vec<String> = (0..5).map(|n| standin.state().deliver("inbox", &format!("Message {n}"), false)).collect();
    let fetch = |ids: &[String]| EwsFetchRequest { email: "ada@example.org".into(), url: URL.into(), ids: ids.to_vec(), ..Default::default() };
    let cancel = AtomicBool::new(false);
    let all = block_on(crate::run::fetch_batch(&client(), &standin, &fetch(&ids), &cancel, &mut |_| true, usize::MAX, 0)).unwrap();
    assert_eq!(all.fetched.len(), 5);
    // Room for the two first messages and one more of that size: it stops before the fourth.
    let one = all.fetched[0].mime.len();
    let got = block_on(crate::run::fetch_batch(&client(), &standin, &fetch(&ids), &cancel, &mut |_| true, 3 * one, one)).unwrap();
    let taken = got.fetched.len();
    assert!((2..5).contains(&taken), "{taken}");
    // What it holds is within the limit, and one more answer of that size would not have fitted.
    let held: usize = got.fetched.iter().map(|f| f.mime.len()).sum();
    assert!(held <= 3 * one, "{held} held, limit {}", 3 * one);
    assert!(held + one > 3 * one, "{held} held: one more would still fit");
    assert!(got.missing.is_empty() && got.failed.is_empty() && !got.offline && got.errors.is_empty(), "{:?}", got.errors);
    // The ids it didn't ask for are in no list: the next fetch takes them.
    let next = block_on(crate::run::fetch_batch(&client(), &standin, &fetch(&ids[taken..]), &cancel, &mut |_| true, usize::MAX, 0)).unwrap();
    assert_eq!(next.fetched.len(), 5 - taken);
}

#[test]
fn a_fetch_with_a_refused_sign_in_says_so() {
    let standin = StandIn::new();
    let id = standin.state().deliver("inbox", "Kickoff", false);
    let wrong = Client::new(URL, Secret::basic("ada", "nope").unwrap()).unwrap();
    let fetch = EwsFetchRequest { ids: vec![id], ..Default::default() };
    let got = block_on(fetch_messages(&wrong, &standin, &fetch, &AtomicBool::new(false), &mut |_| true)).unwrap();
    assert!(got.fetched.is_empty() && got.errors.len() == 1);
}

#[test]
fn the_requests_hold_to_the_schema_and_write_nothing() {
    let standin = StandIn::new();
    standin.state().deliver("inbox", "Kickoff", false);
    let (_, _) = run(&standin, &request());
    let state = standin.state();
    assert!(state.writes.is_empty());
    assert!(
        state.requests.iter().all(|r| r.status == 200),
        "{:?}",
        state.requests.iter().map(|r| (&r.operation, r.status, &r.code)).collect::<Vec<_>>()
    );
    let operations: Vec<&str> = state.requests.iter().map(|r| r.operation.as_str()).collect();
    // (The server's own folders first, #779, then the special ones, then the folder list.)
    assert_eq!(operations.iter().take(3).collect::<Vec<_>>(), [&"GetFolder", &"GetFolder", &"SyncFolderHierarchy"]);
    // (Five folders of mail: the server's Outbox, empty, is not read, #747.)
    assert!(operations.iter().skip(3).all(|o| *o == "SyncFolderItems") && operations.len() == 8, "{operations:?}");
}

#[test]
fn a_run_is_called_off_before_its_next_request() {
    let standin = StandIn::new();
    let cancel = AtomicBool::new(true);
    let mut pieces = Vec::new();
    block_on(sync_mail(&client(), &standin, &request(), &cancel, &mut |_| true, &mut |piece| pieces.push(piece))).unwrap();
    assert_eq!(pieces.len(), 1);
    assert!(last(&pieces).stopped && standin.state().requests.is_empty());
}

// ---- the owner's signature (#484) ----

fn with_signature() -> StandIn {
    let standin = StandIn::new();
    standin.state().user_options = Some(vec![
        ("signaturehtml".into(), "String".into(), vec!["<div>Ada</div>".into()]),
        ("signaturetext".into(), "String".into(), vec!["Ada".into()]),
        ("autoaddsignature".into(), "Boolean".into(), vec!["true".into()]),
    ]);
    standin
}

fn asked_for_the_signature(standin: &StandIn) -> usize {
    standin.state().requests.iter().filter(|r| r.operation == "GetUserConfiguration").count()
}

#[test]
fn the_signature_is_asked_for_once_at_the_end_of_a_run_that_wants_it_and_comes_in_the_last_piece() {
    let standin = with_signature();
    let (pieces, _) = run(&standin, &EwsMailRequest { signature: true, ..request() });
    let found = last(&pieces).signature.as_ref().expect("the last piece carries it");
    assert_eq!((found.html.as_str(), found.text.as_str(), found.on_new, found.on_reply), ("<div>Ada</div>", "Ada", true, false));
    assert!(pieces[..pieces.len() - 1].iter().all(|p| p.signature.is_none()));
    assert_eq!(asked_for_the_signature(&standin), 1);
    // The signature is asked for after the mail: it never delays what the owner is waiting for.
    let operations: Vec<String> = standin.state().requests.iter().map(|r| r.operation.clone()).collect();
    assert_eq!(operations.last().map(String::as_str), Some("GetUserConfiguration"), "{operations:?}");
    assert!(standin.state().writes.is_empty());
}

#[test]
fn a_run_that_does_not_ask_for_it_does_not_ask_the_server() {
    let standin = with_signature();
    let (pieces, _) = run(&standin, &request());
    assert!(pieces.iter().all(|p| p.signature.is_none()));
    assert_eq!(asked_for_the_signature(&standin), 0);
}

#[test]
fn the_inbox_pass_never_asks_for_it() {
    let standin = with_signature();
    let (pieces, _) = run(&standin, &EwsMailRequest { signature: true, inbox_pass: true, ..request() });
    assert!(pieces.iter().all(|p| p.signature.is_none()));
    assert_eq!(asked_for_the_signature(&standin), 0);
}

#[test]
fn a_server_that_will_not_say_leaves_the_run_whole() {
    let standin = StandIn::new();
    standin.state().user_options = None;
    let (pieces, _) = run(&standin, &EwsMailRequest { signature: true, ..request() });
    assert!(last(&pieces).signature.is_none() && last(&pieces).errors.is_empty() && last(&pieces).whole, "{:?}", last(&pieces));
    assert_eq!(asked_for_the_signature(&standin), 1);
}

#[test]
fn a_run_that_was_stopped_does_not_ask_for_it() {
    let standin = with_signature();
    let cancel = AtomicBool::new(true);
    let mut pieces = Vec::new();
    block_on(sync_mail(&client(), &standin, &EwsMailRequest { signature: true, ..request() }, &cancel, &mut |_| true, &mut |piece| {
        pieces.push(piece)
    }))
    .unwrap();
    assert!(last(&pieces).stopped && last(&pieces).signature.is_none());
    assert_eq!(asked_for_the_signature(&standin), 0);
}

#[test]
fn a_server_too_busy_to_say_the_signature_leaves_the_run_whole() {
    // (The mail was read; the server asked to be left alone at the signature alone. A server that
    // kept doing that must not keep every run from being whole, or mail removed there stays here.)
    let standin = with_signature();
    standin.state().busy = (0, 30_000);
    standin.state().busy_ops = vec!["GetUserConfiguration".into()];
    let (pieces, _) = run(&standin, &EwsMailRequest { signature: true, ..request() });
    assert!(last(&pieces).signature.is_none());
    assert!(last(&pieces).busy_for.is_none() && last(&pieces).whole, "{:?}", last(&pieces));
    // Asked, then again as often as a busy server is asked again, and then left for a later run.
    assert_eq!(asked_for_the_signature(&standin), 1 + crate::run::BUSY_TRIES as usize, "left for a later run");
}

#[test]
fn a_server_that_forbids_the_signature_alone_leaves_the_run_whole_and_says_nothing() {
    // (The mail was read; only this request was refused. That is told in the log, never put in
    // front of the owner on every run.)
    let standin = with_signature();
    standin.state().refuse_ops = Some((vec!["GetUserConfiguration".into()], 403));
    let (pieces, _) = run(&standin, &EwsMailRequest { signature: true, ..request() });
    assert!(last(&pieces).signature.is_none());
    assert!(last(&pieces).errors.is_empty() && !last(&pieces).stopped && last(&pieces).whole, "{:?}", last(&pieces));
}

#[test]
fn a_password_turned_down_at_the_signature_still_stops_the_run() {
    let standin = with_signature();
    standin.state().refuse_ops = Some((vec!["GetUserConfiguration".into()], 401));
    let (pieces, _) = run(&standin, &EwsMailRequest { signature: true, ..request() });
    assert!(last(&pieces).signature.is_none());
    assert!(last(&pieces).auth_refused && !last(&pieces).whole, "{:?}", last(&pieces));
}

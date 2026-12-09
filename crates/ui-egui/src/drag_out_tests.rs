// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Messages dragged out of the window are written once the pointer is outside it: `.eml` or `.msg`
//! as File › Options chooses, an attachment's chip its file, and the pointer gone (X11) or past
//! the window's edge (Wayland and Windows, where a grab keeps sending motion) is out.

use egui::{Event, Modifiers, PointerButton, Pos2, pos2};
use mailcraft_engine::Session;

use crate::drag_out::{attachment_file, outside};
use crate::mail_view::MessageDrag;
use crate::{MailApp, Services};

const NOW: i64 = 1_791_993_600;

/// A drag out has one folder for every run, so the tests that write in it take turns.
static ONE_AT_A_TIME: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn app() -> MailApp {
    let mut a = MailApp::new(Session::at(mailcraft_engine::sample::mailbox(NOW, 0), NOW, 0), Services::default());
    a.autosave = false;
    a
}

/// One frame of an 800 × 600 window with `events`.
fn frame(ctx: &egui::Context, events: Vec<Event>, then: impl FnOnce(&egui::Context)) {
    let raw = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(Pos2::ZERO, egui::vec2(800.0, 600.0))), events, ..Default::default() };
    let mut then = Some(then);
    ctx.run_ui(raw, |ui| {
        if let Some(then) = then.take() {
            then(ui.ctx());
        }
    })
    .drop_without_applying_deltas();
}

fn button(pos: Pos2, pressed: bool) -> Event {
    Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE }
}

/// The window with a press inside it and a message being dragged, the pointer then at `to`.
fn dragging(a: &MailApp, ctx: &egui::Context, to: Pos2) {
    let id = a.session.mailbox.messages.values().find(|m| !m.draft && !m.subject.trim().is_empty()).map(|m| m.id).expect("sample mail");
    frame(ctx, vec![Event::PointerMoved(pos2(100.0, 100.0)), button(pos2(100.0, 100.0), true)], |ctx| {
        egui::DragAndDrop::set_payload(ctx, MessageDrag(vec![id]));
    });
    frame(ctx, vec![Event::PointerMoved(to)], |_| {});
}

#[test]
fn while_the_pointer_is_inside_the_window_nothing_is_written() {
    let (mut a, ctx) = (app(), egui::Context::default());
    dragging(&a, &ctx, pos2(300.0, 300.0));
    frame(&ctx, vec![], |ctx| assert!(a.take_drag_out(ctx).is_none()));
    assert!(egui::DragAndDrop::has_payload_of_type::<MessageDrag>(&ctx), "the drag inside the window goes on");
}

#[test]
fn a_pointer_that_grazes_the_edge_keeps_the_drag_inside_the_window() {
    let (mut a, ctx) = (app(), egui::Context::default());
    dragging(&a, &ctx, pos2(810.0, 300.0));
    frame(&ctx, vec![], |ctx| assert!(a.take_drag_out(ctx).is_none()));
    assert!(egui::DragAndDrop::has_payload_of_type::<MessageDrag>(&ctx), "a move to a folder goes on");
}

/// X11 stops reporting the pointer once it leaves the window: gone with a drag under way is out,
/// so the drag out happens there.
#[test]
fn a_pointer_the_window_no_longer_knows_is_out() {
    let _turn = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    let (mut a, ctx) = (app(), egui::Context::default());
    dragging(&a, &ctx, pos2(790.0, 300.0));
    let mut taken = None;
    frame(&ctx, vec![Event::PointerGone], |ctx| taken = a.take_drag_out(ctx));
    let out = taken.expect("the message is written");
    assert_eq!(out.files.len(), 1);
    out.remove().unwrap();
}

#[test]
fn a_drag_whose_pointer_leaves_the_window_is_out() {
    let ctx = egui::Context::default();
    frame(&ctx, vec![Event::PointerMoved(pos2(20.0, 20.0)), button(pos2(20.0, 20.0), true)], |_| {});
    // Far enough to be a drag, still inside.
    frame(&ctx, vec![Event::PointerMoved(pos2(120.0, 120.0))], |_| {});
    assert!(!ctx.input(outside), "inside the window it is not out");
    // Past the edge: outside.
    frame(&ctx, vec![Event::PointerMoved(pos2(900.0, 120.0))], |_| {});
    assert!(ctx.input(outside), "past the edge it is out");
}

#[test]
fn a_drag_whose_pointer_is_gone_is_out() {
    let ctx = egui::Context::default();
    frame(&ctx, vec![Event::PointerMoved(pos2(20.0, 20.0)), button(pos2(20.0, 20.0), true)], |_| {});
    frame(&ctx, vec![Event::PointerMoved(pos2(120.0, 120.0))], |_| {});
    frame(&ctx, vec![Event::PointerGone], |_| {});
    assert!(ctx.input(outside), "gone is out");
}

#[test]
fn a_click_without_a_drag_is_not_out() {
    let ctx = egui::Context::default();
    frame(&ctx, vec![Event::PointerMoved(pos2(20.0, 20.0)), button(pos2(20.0, 20.0), true)], |_| {});
    frame(&ctx, vec![Event::PointerGone], |_| {});
    assert!(!ctx.input(outside), "a press that never moved is no drag");
}

#[test]
fn the_folder_is_this_runs_own_and_its_files_are_known_as_ours() {
    let _turn = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    let (mut a, ctx) = (app(), egui::Context::default());
    let id = a.session.mailbox.messages.values().find(|m| !m.draft && !m.subject.trim().is_empty()).map(|m| m.id).expect("sample mail");
    // Another running copy's folder, written a moment ago: a sweep leaves it alone.
    let other = std::env::temp_dir().join(format!("mailcraft-drag-{}", u32::MAX));
    std::fs::create_dir_all(&other).expect("other folder");
    let out = dragged_out(&mut a, &ctx, vec![id]).expect("written");
    assert!(out.folder.ends_with(format!("mailcraft-drag-{}", std::process::id())), "{}", out.folder.display());
    assert!(super::drag_out::is_ours(&out.files[0]));
    assert!(!super::drag_out::is_ours(&other.join("0").join("a.eml")));
    assert!(other.exists(), "another copy's drag is not swept away");
    let _ = std::fs::remove_dir_all(&other);
    out.remove().unwrap();
}

#[test]
fn a_pointer_that_leaves_the_window_with_the_button_down_takes_the_message_as_an_eml() {
    let _turn = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    let (mut a, ctx) = (app(), egui::Context::default());
    dragging(&a, &ctx, pos2(2000.0, 300.0));
    let mut taken = None;
    frame(&ctx, vec![], |ctx| taken = a.take_drag_out(ctx));
    let out = taken.expect("written");
    assert_eq!(out.files.len(), 1);
    let file = &out.files[0];
    assert_eq!(file.extension().and_then(|e| e.to_str()), Some("eml"));
    let bytes = std::fs::read(file).expect("the file is there");
    let text = String::from_utf8_lossy(&bytes);
    assert!(text.contains("Subject:") && text.contains("From:"), "it is a message: {text:.200}");
    assert!(!egui::DragAndDrop::has_payload_of_type::<MessageDrag>(&ctx), "the drag inside the window is over");
    let folder = out.folder.clone();
    out.remove().unwrap();
    assert!(!folder.exists(), "the folder goes with the drag");
}

#[test]
fn a_message_dragged_out_is_written_as_a_msg_when_options_choose_it() {
    let _turn = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    let (mut a, ctx) = (app(), egui::Context::default());
    a.session.prefs.save_message_format = mailcraft_engine::SaveMessageFormat::Msg;
    let id = a.session.mailbox.messages.values().find(|m| !m.draft && !m.subject.trim().is_empty()).map(|m| m.id).expect("sample mail");
    let out = dragged_out(&mut a, &ctx, vec![id]).expect("written");
    assert_eq!(out.files[0].extension().and_then(|e| e.to_str()), Some("msg"), "named as File › Options chooses");
    let bytes = std::fs::read(&out.files[0]).expect("the file is there");
    assert!(bytes.starts_with(&[0xD0, 0xCF, 0x11, 0xE0]), "an Outlook message file, not an Internet one");
    out.remove().unwrap();
}

#[test]
fn an_attachment_dragged_out_is_written_as_the_file_it_names() {
    let now = 1_800_000_000;
    let mut a = MailApp::new(Session::at(mailcraft_engine::sample::mailbox(now, 0), now, 0), Services::default());
    a.autosave = false;
    let (id, name) = a
        .session
        .mailbox
        .messages
        .values()
        .find_map(|m| m.attachments.first().map(|a| (m.id, a.name.clone())))
        .expect("the sample mailbox has a message with an attachment");
    let folder = std::env::temp_dir().join(format!("mailcraft-drag-test-{}-attachment", std::process::id()));
    let _ = std::fs::remove_dir_all(&folder);
    std::fs::create_dir_all(&folder).expect("a folder to drag into");
    let file = attachment_file(&mut a, id, 0, &folder).expect("the attachment is written");
    assert_eq!(file.file_name().and_then(|f| f.to_str()), Some(mailcraft_engine::opening::save_name(&name).as_str()));
    assert!(std::fs::metadata(&file).is_ok_and(|m| m.len() > 0), "the file has the attachment's bytes");
    let _ = std::fs::remove_dir_all(&folder);
}

#[test]
fn more_messages_than_the_most_are_left_out_and_the_status_bar_says_so() {
    let _turn = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    let (mut a, ctx) = (app(), egui::Context::default());
    let id = a.session.mailbox.messages.values().find(|m| !m.draft && !m.subject.trim().is_empty()).map(|m| m.id).expect("sample mail");
    frame(&ctx, vec![Event::PointerMoved(pos2(100.0, 100.0)), button(pos2(100.0, 100.0), true)], |ctx| {
        egui::DragAndDrop::set_payload(ctx, MessageDrag(vec![id; 21]));
    });
    frame(&ctx, vec![Event::PointerMoved(pos2(2000.0, 300.0))], |_| {});
    let mut taken = None;
    frame(&ctx, vec![], |ctx| taken = a.take_drag_out(ctx));
    let out = taken.expect("the first twenty are written");
    assert_eq!(out.files.len(), 20);
    assert!(a.status_msg.as_ref().is_some_and(|(said, _)| said.contains("couldn't be dragged out")), "the 21st is not dropped in silence");
    out.remove().unwrap();
}

/// The sample message dragged out, made one of an Exchange account that keeps no bytes it came as:
/// the kind Save Message As asks the server's copy of.
fn exchange_message(a: &mut MailApp) -> mailcraft_model::Id {
    let id = a.session.mailbox.messages.values().find(|m| !m.draft && !m.subject.trim().is_empty()).map(|m| m.id).expect("sample mail");
    let account = a.session.mailbox.message(id).expect("message").account;
    a.session.mailbox.account_mut(account).expect("account").kind = mailcraft_model::AccountKind::Exchange;
    let m = std::sync::Arc::make_mut(a.session.mailbox.messages.get_mut(&id).expect("message"));
    m.server = Some(mailcraft_model::sync::ServerMessage { id: "A1".into(), ..Default::default() });
    id
}

/// Drags `ids` out of the window and takes what is written.
fn dragged_out(a: &mut MailApp, ctx: &egui::Context, ids: Vec<mailcraft_model::Id>) -> Option<super::drag_out::Outgoing> {
    frame(ctx, vec![Event::PointerMoved(pos2(100.0, 100.0)), button(pos2(100.0, 100.0), true)], |ctx| {
        egui::DragAndDrop::set_payload(ctx, MessageDrag(ids));
    });
    frame(ctx, vec![Event::PointerMoved(pos2(2000.0, 300.0))], |_| {});
    let mut taken = None;
    frame(ctx, vec![], |ctx| taken = a.take_drag_out(ctx));
    taken
}

#[test]
fn a_message_of_an_exchange_account_is_written_rebuilt_at_once_and_nothing_is_said() {
    let _turn = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    let (mut a, ctx) = (app(), egui::Context::default());
    let id = exchange_message(&mut a);
    let m = a.session.mailbox.message(id).expect("message");
    assert!(mailcraft_engine::sync_driver::as_received::to_ask(&a.session, m), "one Save Message As asks the server for");
    let out = dragged_out(&mut a, &ctx, vec![id]).expect("written");
    assert_eq!(out.files.len(), 1);
    let text = String::from_utf8_lossy(&std::fs::read(&out.files[0]).expect("the file is there")).into_owned();
    assert!(text.contains("Subject:") && text.contains("From:"), "it is a message: {text:.200}");
    assert!(a.status_msg.is_none(), "nothing was left out");
    out.remove().unwrap();
}

#[test]
fn a_message_that_cannot_be_written_is_left_out_and_the_status_bar_says_so() {
    let _turn = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    let (mut a, ctx) = (app(), egui::Context::default());
    let id = exchange_message(&mut a);
    // Only its headers are here, as a listing brings it: it can't be saved as a message.
    std::sync::Arc::make_mut(a.session.mailbox.messages.get_mut(&id).expect("message")).unfetched = true;
    assert!(dragged_out(&mut a, &ctx, vec![id]).is_none(), "nothing could be written");
    assert!(a.status_msg.as_ref().is_some_and(|(said, _)| said.contains("couldn't be dragged out")), "not dropped in silence");
}

#[test]
fn nothing_is_written_when_no_message_is_dragged() {
    let (mut a, ctx) = (app(), egui::Context::default());
    frame(&ctx, vec![Event::PointerMoved(pos2(100.0, 100.0)), button(pos2(100.0, 100.0), true)], |_| {});
    frame(&ctx, vec![Event::PointerMoved(pos2(2000.0, 300.0))], |_| {});
    frame(&ctx, vec![], |ctx| assert!(a.take_drag_out(ctx).is_none()));
}

#[cfg(unix)]
#[test]
fn a_folder_that_cannot_be_taken_away_is_a_failure_said_and_one_gone_already_is_none() {
    use std::os::unix::fs::PermissionsExt;
    let folder = std::env::temp_dir().join(format!("mailcraft-drag-test-held-{}", std::process::id()));
    let file = folder.join("0").join("a.eml");
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(&file, b"Subject: a\r\n\r\n").unwrap();
    // (Its files can't be taken out of it, as when the system still holds one.)
    std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(0o500)).unwrap();
    let held = super::drag_out::Outgoing { folder: folder.clone(), files: vec![file] }.remove();
    std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(0o700)).unwrap();
    assert!(held.is_err(), "the failure is told, not dropped");
    super::drag_out::Outgoing { folder: folder.clone(), files: Vec::new() }.remove().unwrap();
    assert!(!folder.exists());
    super::drag_out::Outgoing { folder, files: Vec::new() }.remove().unwrap();
}

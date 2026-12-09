// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Messages dragged out of the window (#2306): when the pointer leaves it with the button still
//! down, the messages being dragged are written as files — `.eml` or `.msg`, as File › Options
//! chooses — in a folder of their own, and an attachment's chip carries its file the same way
//! (#126). The host hands them to the system's drag (`apps/mailcraft`'s own on Windows; the
//! `mailcraft-drag-out` crate on Linux, XDND or the compositor's drag with its icon), which puts
//! them wherever they are let go: the desktop, a folder in Explorer, a file manager. The folder is
//! taken away when the drag ends, and what a run leaves behind goes with a later sweep once stale.

use std::path::PathBuf;

use serde_json::json;

use crate::MailApp;
use crate::mail_view::{AttachmentDrag, MessageDrag};

/// The most messages one drag out writes: each is written whole before the drag starts.
const MOST: usize = 20;

/// How far past the window's edge the pointer goes before the drag leaves it, in points: a drag to a
/// folder that grazes the edge stays a drag inside the window.
const EXIT_MARGIN: f32 = 24.0;

/// The start of every drag-out folder's name, in the system's temporary folder.
const PREFIX: &str = "mailcraft-drag-";

/// A drag-out folder this old is a leftover of a run that ended without taking it away (a crash):
/// a running copy keeps its folder only while one drag lasts.
const STALE: std::time::Duration = std::time::Duration::from_secs(24 * 60 * 60);

/// The files of the last drag, taken away when the next one starts (the drop target may still be
/// copying them when the drag itself is over — Wayland's is over when it starts), or when the
/// program quits.
static LAST: std::sync::Mutex<Option<PathBuf>> = std::sync::Mutex::new(None);

/// The folder of this run's drag outs: one for each running copy of the program, so that two never
/// take away each other's files. What a crash left in one (mail) goes with a later sweep once stale.
fn folder() -> PathBuf {
    std::env::temp_dir().join(format!("{PREFIX}{}", std::process::id()))
}

/// Whether `path` is one of this run's drag-out files: let go back over the window, it is gone.
pub fn is_ours(path: &std::path::Path) -> bool {
    path.starts_with(folder())
}

/// Takes away what this run's drag outs left behind, and the drag-out folders of other runs that
/// are stale (never another running copy's).
pub fn sweep() {
    if let Err(e) = remove_folder(&folder()) {
        log::warn!("a drag out's files couldn't be taken away from the temporary folder: {e}");
    }
    let Ok(entries) = std::fs::read_dir(std::env::temp_dir()) else { return };
    for entry in entries.flatten() {
        let name = entry.file_name();
        // `mailcraft-drag` alone is the folder of the first builds, which every copy shared.
        if !name.to_string_lossy().starts_with(PREFIX) && name != "mailcraft-drag" {
            continue;
        }
        let stale = entry.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).is_some_and(|age| age > STALE);
        if stale {
            let _ = std::fs::remove_dir_all(entry.path());
        }
    }
}

/// The files of a drag out, in a folder that is the drag's own: [`Outgoing::remove`] takes it away
/// when the drag is over, [`defer`] holds it while the system may still be copying from it.
pub struct Outgoing {
    pub folder: PathBuf,
    pub files: Vec<PathBuf>,
}

impl Outgoing {
    /// The folder and what is in it, once the system is done with the files. What can't be taken
    /// away now (a file the system still holds) goes with the sweep when the window closes, else
    /// with one at the next start once stale ([`sweep`]).
    pub fn remove(self) -> std::io::Result<()> {
        remove_folder(&self.folder)
    }
}

/// Takes away what the last drag left to [`defer`], if any, at quit.
pub fn clear_scratch() {
    if let Some(last) = LAST.lock().ok().and_then(|mut last| last.take()) {
        let _ = std::fs::remove_dir_all(last);
    }
}

/// Holds `folder` for the system to finish copying from: taken away when the next drag out starts
/// or at quit ([`clear_scratch`]), and by the sweep once stale whatever happens.
pub fn defer(folder: PathBuf) {
    if let Ok(mut last) = LAST.lock() {
        *last = Some(folder);
    }
}

/// Takes `folder` away; one that is gone already is no failure.
fn remove_folder(folder: &std::path::Path) -> std::io::Result<()> {
    match std::fs::remove_dir_all(folder) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

/// Whether a drag is under way with its pointer out of the window: gone (X11 stops reporting the
/// pointer once it leaves), or its last position past the window's edge (Wayland and Windows,
/// where a grab keeps sending motion outside) — [`EXIT_MARGIN`] past it, so a graze stays a move
/// to a folder. A press that never moved is no drag.
pub(crate) fn outside(i: &egui::InputState) -> bool {
    let window = i.viewport_rect().expand(EXIT_MARGIN);
    i.pointer.is_decidedly_dragging() && (i.pointer.hover_pos().is_none() || i.pointer.latest_pos().is_some_and(|at| !window.contains(at)))
}

impl MailApp {
    /// The messages being dragged — or the one attachment — written as files, once the pointer has
    /// left the window: the drag inside the window ends there (a drop on a folder is over). None
    /// while the pointer is inside, when nothing is dragged, or when nothing could be written.
    /// Messages are written as `.eml` or `.msg`, as File › Options chooses, from what this computer
    /// keeps of them, as `file.exportMessage` does for one the server holds no bytes of: a message
    /// of an Exchange, Microsoft or JMAP account keeps no bytes it came as, and the drag can't wait
    /// for its server's copy. A message that could not be written (more than [`MOST`], or one
    /// `file.exportMessage` refuses) is left out, and the status bar says so.
    pub fn take_drag_out(&mut self, ctx: &egui::Context) -> Option<Outgoing> {
        let messages = egui::DragAndDrop::payload::<MessageDrag>(ctx).map(|drag| drag.0.clone());
        let attachment = egui::DragAndDrop::payload::<AttachmentDrag>(ctx).map(|drag| (drag.id, drag.index));
        if messages.is_none() && attachment.is_none() {
            return None;
        }
        // A frame now and then while it is held: on Wayland an implicit grab keeps sending motion
        // even outside the window (so no "pointer gone" arrives), and the frame that sees the
        // pointer outside must still come.
        ctx.request_repaint_after(std::time::Duration::from_millis(50));
        if !ctx.input(outside) {
            return None;
        }
        log::info!(
            "drag: the pointer left the window; handing over {}",
            match attachment {
                Some((id, index)) => format!("attachment {index} of message {id}"),
                None => format!("{} message(s)", messages.as_ref().map_or(0, |drag| drag.len().min(MOST))),
            }
        );
        egui::DragAndDrop::clear_payload(ctx);
        // The files of the drag before this one have been copied by now.
        if let Some(previous) = LAST.lock().ok().and_then(|mut last| last.take()) {
            let _ = std::fs::remove_dir_all(previous);
        }
        let folder = folder();
        sweep();
        let mut left_out = false;
        let mut files = Vec::new();
        if let Some((id, index)) = attachment {
            // An attachment's chip carries its file (#126).
            match attachment_file(self, id, index, &folder) {
                Some(file) => files.push(file),
                None => log::warn!("drag: the attachment of message {id} could not be written"),
            }
        } else if let Some(ids) = messages {
            for (n, id) in ids.iter().enumerate() {
                if n >= MOST {
                    left_out = true;
                    break;
                }
                match message_file(self, *id, n, &folder) {
                    Some(file) => files.push(file),
                    None => left_out = true,
                }
            }
        }
        if left_out {
            self.status(tl!("Some messages couldn't be dragged out: any beyond the first 20, and those that couldn't be written."));
        }
        if files.is_empty() {
            let _ = std::fs::remove_dir_all(&folder);
            return None;
        }
        Some(Outgoing { folder, files })
    }
}

/// One message written into `folder/<n>`, as File › Options chooses (`.eml` or `.msg`), named from
/// its subject. A folder for each, so that two messages with one subject keep both names.
fn message_file(app: &mut MailApp, id: u64, n: usize, folder: &std::path::Path) -> Option<PathBuf> {
    let subject = app.session.mailbox.message(id).map(|message| message.subject.clone())?;
    let name = mailcraft_engine::opening::drag_name(&subject, app.session.prefs.save_message_format);
    let dir = folder.join(n.to_string());
    std::fs::create_dir_all(&dir).ok()?;
    let path = dir.join(name);
    app.session.run("file.exportMessage", &json!({"id": id, "path": path.to_string_lossy()})).ok()?;
    Some(path)
}

/// Attachment `index` of message `id` written into `folder/<n>`, named as Save As names it (#126).
/// Its bytes go through `mail.saveAttachment`, so a file the mailbox keeps on disk is read from
/// there, and the file is marked as from the Internet as every save of a sender's bytes is.
pub(crate) fn attachment_file(app: &mut MailApp, id: u64, index: usize, folder: &std::path::Path) -> Option<PathBuf> {
    let name = app.session.mailbox.message(id).and_then(|m| m.attachments.get(index)).map(|a| mailcraft_engine::opening::save_name(&a.name))?;
    let dir = folder.join(index.to_string());
    std::fs::create_dir_all(&dir).ok()?;
    let path = dir.join(name);
    app.session.run("mail.saveAttachment", &json!({"id": id, "index": index, "path": path.to_string_lossy()})).ok()?;
    Some(path)
}

# This fork: what is ours on top of upstream

> **Last reviewed:** 2026-12-08 · **Last updated:** 2026-12-08 · **Change:** minor

MailCraft here is built from [UCS-Care-Group/mailcraft](https://github.com/UCS-Care-Group/mailcraft)
and published from [E-T-I-Srl-Terni/mailcraft](https://github.com/E-T-I-Srl-Terni/mailcraft). Upstream is the base; this
fork adds the work below on top. **A rebase onto `upstream/main` must never drop any of it.** When a
rebase is made, walk this list before pushing (the last section is the checklist).

This fork is made by **Tiziano Bacocco** and **E.T.I. Srl (Terni)**. As [TRADEMARKS.md](../TRADEMARKS.md)
asks of a changed version, the program is named **UltraGPWare**: every name the owner sees — the
window, the dialogs, About, the messages — says so, and About credits the fork; the repository
(`E-T-I-Srl-Terni/mailcraft`, moved there on 2026-12-11), the crates and the source's own origin rows (SPDX, comments) keep their names.

## How the tree is kept

- `main` is a linear history: upstream's commits, then this fork's (rebased, never merged in the
  other direction). `git rebase upstream/main` is the workflow; `rerere` is on, and conflicts are
  expected in the Android app, `crates/mobile`, the catalogues and `docs/`.
- Upstream's newer implementation always wins where both sides have the same feature, and the fork's
  work is adapted on top of it (that is the rule the rebases follow).
- After a rebase: `cargo xtask i18n`, `cd apps/mailcraft-android && ./gradlew recordPaparazziDebug`
  when a phone screen changed, then `cargo xtask mobile` and `cargo xtask ci`.
- Local builds are unmasked from the store's copy: `mailcraft.applicationId` in
  `~/.gradle/gradle.properties` (see [android.md](android.md), "Building beside the store's copy").

## The fork's own work, by area

Each line names what it does and where its tests live; if a rebase touches those files, look here.

### Android app (`apps/mailcraft-android`)

| Ours | Where |
|---|---|
| The package can be named per build (`mailcraft.applicationId`), so a local build installs beside the store's copy | `app/build.gradle.kts` (`val appId`), `docs/android.md` |
| The phone's own Calendar and Contacts apps mirror every account that has a calendar server (CalDAV/CardDAV), whatever its kind — a Linchange or IMAP account with calendars, not only a calendars-only account | `SystemSync.kt`, `MainActivity.kt`, `crates/mobile/src/queries.rs` (`has_calendars`), `Inbox.kt` (`AccountItem.calendars`) |
| IMAP accounts added from Add Account, tried before adding, edited afterwards, and Send/Receive covering them (Graph round, then IMAP, then Exchange); a message sent from the phone goes with a round of its own account started as it is sent, over its SMTP server | `AccountsController.kt`, `ImapAccountScreen.kt`, `MailCraftApplication.kt` (`syncAll`), `ComposeHost.kt` (`roundFor`), `crates/mobile/src/imap_tests.rs` |
| Exchange server accounts on the phone (EWS) | `Accounts.kt`, `crates/mobile/src` (EWS), `MailCraftApplication.kt` |
| Linchange sign-in through the server's page, with the server found from the domain's mail exchangers | `crates/mobile/src/accounts.rs` (`add_linchange_account`, `linchange_target`), `crates/mobile/src/linchange_tests.rs` |
| Swipe actions with an off switch, folded accounts in the drawer, and their preferences | `SwipePrefs.kt`, `FolderPrefs.kt`, `Shell.kt`, `MainActivity.kt` |
| detekt/Android Lint as errors kept green: IO dispatcher injected, `SyncService` abstract with its reason | `MailCraftApplication.kt`, `MailCraftSyncAdapter.kt` |

### Calendar and contacts servers (#209, on both platforms)

Upstream's D5 (calendars down), D6 (appointments up), D7 (a server's own password, and
File › Info › Calendars and Contacts with Find) are the base. This fork adds:

| Ours | Where |
|---|---|
| Calendar and contacts servers are **always on** (desktop and phone; no switch turns them off) | `apps/mailcraft/src/main.rs`, `crates/mobile/src/core.rs` |
| A Linchange account is **added with the calendar and contact homes its server names**, found at sign-in from the server's own mail host with the application password the approval made (desktop and phone) | `crates/net/src/dav_find.rs` (`find_linchange_homes`), `apps/mailcraft/src/main.rs` (`linchange_sign_in`), `crates/ui-egui/src/{account_setup.rs,lib.rs}` (`LinchangeApproval`), `crates/mobile/src/accounts.rs` |
| The subscribed calendars section of File › Info lists each account's calendar server with Set Up…/Change…, opening the same Calendars and Contacts window | `crates/ui-egui/src/backstage.rs`, `dav_settings.rs` |
| **A new account of calendars and address books alone** is added from File › Info (Add Calendars and Contacts Account…, e.g. Nextcloud): its name may be any name (not only an address), its user name and password, Find or typed addresses, and no mail | `crates/ui-egui/src/dav_settings.rs` (`DavSettings::adding`, `save`), `backstage.rs` (the tile), `dialogs.rs` (`davSettings` with `add`) |
| **Conflicts never overwrite the server's copy**: a change made here on a version the server has changed since is held, and File › Info › Calendars and Contacts asks which copy to keep ("Keep Mine" / "Keep the Server's"); a setting keeps both instead (the server's read, what changed here made as a copy of its own). The same holds for an Exchange server account (`ChangeKey` + `NeverOverwrite`, `directory::updated`) | `crates/engine/src/cmd/dav_sync.rs` (`take_updated`, `keep_both`, `sync.davConflicts`, `sync.davResolve`), `crates/ews/src/{directory_run.rs,directory.rs}` (`is_conflict`, `updated`, `ChangeKey`), `Prefs::dav_conflicts` (`file.options` `davConflicts`), `crates/ui-egui/src/dav_settings.rs` |
| A repeating appointment on a calendar server is made, changed and deleted as a whole, its rule included, and a meeting made there goes up with who is invited (the server schedules it) once the owner says `send` | `crates/engine/src/cmd/remote.rs` (`dav_changeable`), `crates/engine/src/cmd/dav_sync.rs` (`also_changed`), `crates/engine/src/cmd/calendar.rs` (`create`) |
| **Look Again** on an invitation asks the account's own calendar server or Exchange server, not only Microsoft: the reading pane starts a read of that server straight away | `crates/ui-egui/src/dav_job.rs` (`dav_ask_now`, `ask_now`, `job_around`), `crates/ui-egui/src/ews_calendar.rs` (`ews_calendar_around`), `crates/engine/src/cmd/calendar/invitation.rs` (`lookAgain` on a server's calendar) |
| An invitation whose calendar is a calendar **server's** is answered by making the meeting there, since that kind of server never does it itself; the meeting is marked as the organizer's, so its cancellation calls it off, and a calendar the server won't take new events into is refused | `crates/engine/src/cmd/calendar/invitation.rs` (`dav_calendar`, `on_server`, `remove_cancelled`), `crates/engine/src/cmd/remote.rs` (`dav_addable`, `writable_for_new`, `note_created`), `crates/engine/src/cmd/calendar/invitation_tests.rs` |
| **One day of a series** is changed or skipped in the series' own document: a `VEVENT` of the series' `UID` with a `RECURRENCE-ID` of the day's original start, or an `EXDATE` on the master; every other line of the document is kept | `crates/ical/src/patch_occurrence.rs`, `crates/engine/src/cmd/dav_sync.rs` (`updates`, `take_updated`) |

Writes are conditional throughout (`If-Match` on a change or a deletion, `If-None-Match: *` on a
create), so a server's newer copy is never put over; the tests are in
`crates/engine/src/cmd/dav_sync_tests.rs` and `crates/net/src/dav_tests.rs`.

### Exchange server accounts (upstream's #252, #962, #1274)

The desktop keeps an Exchange server account's calendars, address books and to-do lists in step
both ways: changes made here go up before the read (`crates/ews/src/directory_run.rs`), then the
calendars, books and lists come down (`crates/engine/src/cmd/ews_directory.rs`,
`crates/ui-egui/src/ews_calendar.rs`). **Writes are conditional, as DAV's are**: an update or a
deletion carries the `ChangeKey` the change was made on, with `ConflictResolution=NeverOverwrite`,
so a copy the server changed since is answered `ErrorIrresolvableConflict`, never put over. The
engine holds it and asks the owner which copy to keep, exactly as for DAV
(`sync.davConflicts`, `sync.davResolve`, `Prefs::dav_conflicts`), and an update the server refused
is no longer taken as done (`directory::updated`). A contact goes into the address book it is in
(`people.new` `addressBook`, `people.addressBooks`), and a to-do into its list. An Exchange server
account has no CalDAV or CardDAV server beside it: `dav_account::may_have` keeps it out of the
calendar-server settings, and its card in File › Info says its calendars, contacts and tasks come
from the Exchange server.

The same accounts' mail is the fork's own too: a page of changes is taken in whole rather than cut
(`crates/ews/src/hierarchy.rs`, `crates/ews/src/run.rs`), a page of fifty thousand read states is
parsed, a message of up to 200 MB comes down whole, an answer that couldn't be used says which way
and is kept to look at, and a download that gave up on a message says why and asks again
(`crates/engine/src/cmd/device_limits_tests.rs`, `crates/ui-egui/src/ews_mail.rs`,
`docs/exchange-servers.md`).

### Mail, files and the writer

| Ours | Where |
|---|---|
| **Outlook `.msg` files**: Save Message As writes one, and one dropped on the window, double-clicked or imported is read | `crates/mime-model/src/msg.rs` and its tests, `crates/engine/src/cmd/file.rs` (`saveMessageFormat`) |
| **Dragging a message or a file out of the window** to a folder on Linux, with an icon the compositor draws beside the pointer — this tree's own XDND (X11) and Wayland drag, no third-party drag crate needed — plus the fork's `.msg`/`.eml` payload names, its attachment drag, its own "the pointer is gone" test and the scratch folder taken away once the drag ends | `apps/drag-out/` (`lib.rs`, `x11.rs`, `wayland.rs`), `crates/ui-egui/src/drag_out.rs`. On Windows the drag is upstream's (#2306, below) |
| A **sent copy** by the address it was sent from, in a chosen folder, read or unread by choice, or kept at all (`file.options` `sentCopy`, `sentFolders`, `sentUnread`) | `crates/engine/src/cmd/sent_folder_tests.rs`, `crates/engine/src/session.rs` (`Prefs::sent_folder`), `crates/model/src/sync/drafts.rs` (`SendUp::sent_folder`) |
| A **spreadsheet grid** copied from Excel kept as a table, and `insert.table` making one | `crates/model/src/rich.rs` (`PastedTable`), `crates/engine/src/cmd/format.rs` (`insert.table`), `crates/ui-egui/src/writing_tools_tests.rs`, `crates/ui-egui/src/compose/spreadsheet_tests.rs` |
| A **table cell** selected, typed in, given its sides, and carrying a picture above its text | `crates/model/src/rich/table_text_tests.rs`, `crates/mime-model/src/rich/table_tests.rs`, `crates/ui-egui/src/compose/table.rs` |
| An **HTML signature** pasted or brought back to rich text keeps its table and its pictures | `crates/engine/src/cmd/signature_tests.rs`, `crates/html` |
| **A message dragged from the list into the one being written** is attached to it whole as an `.eml` (`compose.attachMessage`, also for several messages at once), and **Edit as New Message** opens any message as a new one to write — its subject, text, pictures, files and recipients, less the owner's own addresses (`mail.editAsNew`) | `crates/engine/src/cmd/attach_item.rs` (`attach_messages`), `crates/engine/src/cmd/attach_message_tests.rs`, `crates/engine/src/cmd/compose.rs` (`edit_as_new`), `crates/engine/src/cmd/edit_as_new_tests.rs`, `crates/ui-egui/src/compose/message_drop_tests.rs`, `crates/ui-egui/src/mail_view/edit_as_new_tests.rs` |
| A **.pst** import's bodies going to the content folder as it is read, and the mbox import limits being settings | `crates/engine/src/import_pst.rs`, `crates/engine/src/cmd/file.rs` |
| **The ribbon turned off**: `ui.ribbonMode` `"menus"` (View › Layout, or File › Options › General) puts a classic bar of File, Edit, View, Insert, Format, Tools and Help where the tabs and their band were, holding every command the ribbon's tabs describe, each group a section of a menu and the controls under a button its submenu | `crates/ui-egui/src/classic_menus.rs`, `crates/ui-egui/src/classic_menus_tests.rs` |
| **Print beside the message**: the reading pane's header and a message window's toolbar carry a Print button for the message in front (`file.print`, Ctrl+P), as classic Outlook's toolbar did, the mail Home tab's Respond group has it as a button of its own beside the replies (not under Forward's ▾), and the classic menu bar's File menu has Print… | `crates/ui-egui/src/reading.rs` (`ACTIONS`), `crates/ui-egui/src/windows.rs` (`actions`), `crates/ui-egui/src/ribbon.rs` (Respond), `crates/ui-egui/src/reading/print_tests.rs` |
| **A folder moved or renamed in an IMAP account** reaches the server: IMAP `RENAME` moves its mailbox, its mail and everything below it, and the paths the server gives are taken in before its folder list is read | `crates/proto/src/imap/mod.rs` (`rename`), `crates/net/src/push.rs` (`move_mailboxes`, `where_now`), `crates/engine/src/cmd/account.rs` (`folders_to_move`, `place_below`, `note_folder_move`), `crates/engine/src/cmd/folder_move_tests.rs` |
| **Arch** and **MSI** packages, the latter built on Linux with Docker | `packaging/arch/`, `packaging/windows/docker/` |

### Interface texts

The catalogues (`crates/i18n/po/`) are generated from this tree with `cargo xtask i18n`; after a
rebase they are merged from upstream's and this fork's, then regenerated. Never resolve them by hand.

## What upstream has taken over, so the fork drops it

Where upstream has its own implementation of something the fork also wrote, upstream's is kept and
the fork's commits are dropped on the rebase. What is dropped each time:

| Dropped | Upstream's own |
|---|---|
| "outgoing mail can be signed (#30 parts 4–5)" and the tidy-up that followed it | Upstream's #30: signing and opening Encrypted mail — `crates/openpgp`, `crates/smime`, `crates/mime/src/signing.rs`, `crates/engine/src/cmd/signing.rs`, `crates/ui-egui/src/digital_signatures.rs`, `apps/mailcraft/src/signing.rs` with its `key_holders/`, and the reading pane's signature bar. The fork keeps no signing code of its own. |
| The fork's #209 D7 commits about a calendar server's own password — asking it, remembering it once a server took it, reading it back where it is used, a refusal taking only what was refused, and a refused remembered password asked for again | Upstream's own D7, with the same files: `crates/ui-egui/src/dav_password_ask.rs`, `crates/ui-egui/src/dav_secret_read.rs` and their tests. The fork keeps only what is on top of it: the host's search (`crates/net/src/dav_find.rs`) and the Linchange homes found at sign-in. |
| The fork's own printing of a message (gap 15): `file.print` handing the window printable text, and `apps/mailcraft/src/print.rs` and `crates/ui-egui/src/print.rs` putting it on the printer the owner chose | Upstream's #32: `crates/print` (`mailcraft-print`), `file.print` and `file.saveAsPdf` in `crates/engine/src/cmd/file.rs`, `crates/ui-egui/src/printing.rs` and `apps/mailcraft/src/printers.rs`. The `craft-print` dependency and its `deny.toml` exclusions went with it. What the fork keeps on top of it is the classic ribbon's **Print** in the Respond group, which runs upstream's `file.print`. |
| The fork's #209 D7 Calendars and Contacts window and its Find — the settings pane, the password field before an address is known, the host's search, keeping every home, stopping a closed search at once, the trusted certificate | Upstream's own #1971 D7: `crates/ui-egui/src/dav_settings.rs` and its tests, `crates/net/src/dav_find.rs` and its tests, `crates/ui-egui/src/dav_find.rs`. What the fork keeps on top of it is what upstream doesn't have: adding an account of calendars and address books alone, the status line saying how the last read went, and the search driven by the account's mail exchanger. |
| "the writer's own message type in its property tests" | Upstream's own `crates/mime` property tests already say the same; the commit was dropped as already upstream. |
| The fork's own embedding of a pasted signature's pictures: `edit.paste` reading the HTML with `from_html_with_pictures_any` and matching each `<img>` by its web address | Upstream's #2275 `crates/engine/src/cmd/pasted_pictures.rs`, which keeps a picture written into the HTML as a `data:` address. The fork keeps only what is on top of it: the window downloading the addresses the pasted HTML names (only `https`, bounded, in the background) and handing them to `edit.paste` as `pictures`, which `embed_pictures` writes into the HTML as `data:` addresses for upstream's reader to take |
| `limn-dnd`, the crate the fork used for dragging a file out on Wayland | The fork's own `apps/drag-out/src/wayland.rs` now does it, on the window's own `wl_display`, with the press serial and an icon drawn in code — the thing `limn-dnd` could not do (a drag with no icon is invisible once the pointer leaves the window). |
| The fork's Windows OLE drag (`apps/drag-out/src/windows_drag.rs`, the `drag` crate wired into it there) | Upstream's #2306/#2307: `apps/mailcraft/src/drag_out.rs` hands the drag to the `drag` crate on Windows, with a per-run folder, a sweep at the next start and the folder taken away when the drag ends. The fork's `apps/drag-out` is Linux-only now (Windows used the app's own path); what the fork keeps on top of upstream's is the payload names (`.msg` as the owner sets), the attachment drag, the X11/Wayland side and the deferred scratch removal on Linux. |

Everything else the fork carries is still its own: upstream has no CalDAV/CardDAV writes, no
`crates/net/src/dav_contacts.rs` or `dav_find.rs`, no `crates/ical/src/patch_occurrence.rs`, no
Exchange server calendars, address books and to-dos, no IMAP accounts on the phone, no `.msg`
writing, and no Arch or MSI packaging. (Dragging a message out of the window is upstream's on
Windows now; the fork's own Wayland and X11 drag stays below.)

## Checklist after a rebase

Run these from the repository root; each should still find something.

```bash
grep -q 'mailcraft.applicationId' apps/mailcraft-android/app/build.gradle.kts
grep -q 'fn has_calendars' crates/mobile/src/queries.rs
grep -q 'it.calendars' apps/mailcraft-android/app/src/main/kotlin/work/mailcraft/android/SystemSync.kt
grep -q 'find_linchange_homes' crates/net/src/dav_find.rs crates/mobile/src/accounts.rs
grep -q 'LinchangeApproval' crates/ui-egui/src/account_setup.rs
grep -q 'sync.davConflicts' crates/engine/src/cmd/dav_sync.rs
grep -q 'dav_conflicts' crates/engine/src/session.rs
grep -q 'ConflictResolution' crates/ews/src/directory.rs
grep -q 'fn is_conflict' crates/ews/src/directory_run.rs
grep -q 'fn push' crates/net/src/dav_contacts.rs
grep -q 'pub mod patch' crates/vcard/src/lib.rs
grep -q 'apply_book_contacts' crates/mobile/src/dav.rs
grep -q 'book_contact_upload' crates/ui-egui/src/dav_job.rs
grep -q 'internal suspend fun syncAll' apps/mailcraft-android/app/src/main/kotlin/work/mailcraft/android/MailCraftApplication.kt
grep -q 'roundFor' apps/mailcraft-android/app/src/main/kotlin/work/mailcraft/android/ComposeHost.kt
grep -q 'Calendars and contacts from a server' crates/ui-egui/src/backstage.rs
grep -q 'AccountKind::Imap | AccountKind::Jmap | AccountKind::Dav' crates/engine/src/cmd/dav_account.rs
grep -q 'on_mail_host' crates/net/src/dav_find.rs
grep -q 'file.print' crates/engine/src/cmd/file.rs
grep -q 'Item::small("print", "Print"' crates/ui-egui/src/ribbon.rs
grep -q 'sentCopy' crates/engine/src/cmd/file.rs
grep -q 'saveMessageFormat' crates/engine/src/cmd/file.rs
grep -q 'insert.table' crates/engine/src/cmd/format.rs
grep -q 'PastedTable' crates/model/src/rich.rs
grep -n 'pub mod msg' crates/mime-model/src/lib.rs
grep -q 'fn dav_ask_now' crates/ui-egui/src/dav_job.rs
grep -q 'fn ews_calendar_around' crates/ui-egui/src/ews_calendar.rs
grep -q 'fn dav_addable' crates/engine/src/cmd/remote.rs
grep -q 'fn writable_for_new' crates/engine/src/cmd/remote.rs
grep -q 'pub fn rename' crates/proto/src/imap/mod.rs
grep -q 'fn move_mailboxes' crates/net/src/push.rs
grep -q 'fn folders_to_move' crates/engine/src/cmd/account.rs
grep -q 'fn attach_messages' crates/engine/src/cmd/attach_item.rs
grep -q 'fn edit_as_new' crates/engine/src/cmd/compose.rs
grep -q 'fn take_dropped_messages' crates/ui-egui/src/compose.rs
grep -q 'pub const MENUS' crates/ui-egui/src/classic_menus.rs
grep -q '"print", "Print", "file.print"' crates/ui-egui/src/reading.rs
ls crates/print apps/drag-out packaging/arch packaging/windows/docker
ls apps/drag-out/src/wayland.rs
grep -q 'pub fn start_drag' apps/drag-out/src/lib.rs
grep -q 'drag_out::start' apps/mailcraft/src/main.rs
! grep -q '"craft-print"' Cargo.lock
```

Then the gates: `cargo xtask mobile` and `cargo xtask ci` (plus `recordPaparazziDebug` when a phone
screen changed), and a signed APK into `dist/release/` as [android.md](android.md) says.

## What this fork does not have yet

- **Address books on a calendar server are written back from the desktop only**: the phone reads
  a server's address books and their cards, but a contact made or changed there is not sent to a
  CardDAV server yet. The desktop reads them and writes a contact made, changed or deleted here
  into the card the server sent, with `If-Match` (or `If-None-Match: *` on a create); a conflict is
  held and settled as a calendar's. Calendars are both ways on both platforms.
- A Teams meeting (`online`) is Microsoft's to make, never a calendar server's.
- A series' exception is written into the document the server sent; a mailbox without the
  documents kept (no file, or let go of for room) leaves the day's change waiting for the read
  that brings it (`sync.davRequest`), as for any change written into a document.

## Revision history

| Date | Change | Summary |
|---|---|---|
| 2026-12-08 | minor | Reconciled onto upstream's 2026-12-08 main: every line below still finds its place; upstream's #2298, #2024, #2199, #2244, #964/#1783, #2418 and #2425 take over where they overlap |
| 2026-11-27 | minor | First written: what this fork carries on top of upstream, and how a rebase keeps it |

# This fork: what is ours on top of upstream

> **Last reviewed:** 2026-12-01 · **Last updated:** 2026-11-27 · **Change:** minor

MailCraft here is built from [UCS-Care-Group/mailcraft](https://github.com/UCS-Care-Group/mailcraft)
and published from [tizbac/mailcraft](https://github.com/tizbac/mailcraft). Upstream is the base; this
fork adds the work below on top. **A rebase onto `upstream/main` must never drop any of it.** When a
rebase is made, walk this list before pushing (the last section is the checklist).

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
is no longer taken as done (`directory::updated`).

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

Everything else the fork carries is still its own: upstream has no CalDAV/CardDAV writes, no
`crates/net/src/dav_contacts.rs` or `dav_find.rs`, no `crates/ical/src/patch_occurrence.rs`, no
Exchange server calendars, address books and to-dos, no IMAP accounts on the phone, no printing, no
`.msg` writing, no dragging a message out of the window, and no Arch or MSI packaging.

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
grep -q 'internal suspend fun syncAll' apps/mailcraft-android/app/src/main/kotlin/work/mailcraft/android/MailCraftApplication.kt
grep -q 'roundFor' apps/mailcraft-android/app/src/main/kotlin/work/mailcraft/android/ComposeHost.kt
grep -q 'Calendars and contacts from a server' crates/ui-egui/src/backstage.rs
grep -q 'file.print' crates/engine/src/cmd/file.rs
grep -q 'sentCopy' crates/engine/src/cmd/file.rs
grep -q 'saveMessageFormat' crates/engine/src/cmd/file.rs
grep -n 'pub mod msg' crates/mime-model/src/lib.rs
ls crates/print apps/drag-out packaging/arch
```

Then the gates: `cargo xtask mobile` and `cargo xtask ci` (plus `recordPaparazziDebug` when a phone
screen changed), and a signed APK into `dist/release/` as [android.md](android.md) says.

## What this fork does not have yet

- **Address books on a calendar server are read on the phone only, and nothing is sent up**: the
  desktop does not read CardDAV books yet, and contacts made or changed on either platform are not
  written back to a CardDAV server. Calendars are both ways; contacts are the next part of #209.
- A Teams meeting (`online`) is Microsoft's to make, never a calendar server's.
- A series' exception is written into the document the server sent; a mailbox without the
  documents kept (no file, or let go of for room) leaves the day's change waiting for the read
  that brings it (`sync.davRequest`), as for any change written into a document.

## Revision history

| Date | Change | Summary |
|---|---|---|
| 2026-11-27 | minor | First written: what this fork carries on top of upstream, and how a rebase keeps it |

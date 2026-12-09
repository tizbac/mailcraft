// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The classic menu bar that takes the ribbon's place when the ribbon is turned off: the menus
//! that stand where its tabs and band were, every command the ribbon's tabs describe, the pages
//! File opens, the controls under a ribbon button, and the choice kept with the other view choices.

use egui::{PointerButton, Pos2, vec2};
use egui_kittest::kittest::Queryable as _;
use mailcraft_engine::Session;
use serde_json::{Value, json};

use crate::MailApp;
use crate::Services;
use crate::classic_menus::{Entry, MenuBar, bar, bar_for};
use crate::ribbon::{Mode, describe_tab, hit_id, tabs};

/// Wednesday 2026-10-14 16:00 UTC.
const NOW: i64 = 1_791_993_600;

type Window = egui_kittest::Harness<'static, MailApp>;

/// The sample mailbox with the ribbon laid out `mode`, its reminders put away so the bar can be
/// clicked.
fn window(mode: &str) -> Window {
    let mut app = MailApp::new(Session::at(mailcraft_engine::sample::mailbox(NOW, 0), NOW, 0), Services::default());
    app.autosave = false;
    app.session.driver.set_auto_sync(false);
    app.execute("ui.ribbonMode", json!({"value": mode})).unwrap();
    let mut h = egui_kittest::Harness::builder()
        .with_accessibility_check(false)
        .allow_missing_glyphs()
        .with_size(vec2(1280.0, 800.0))
        .with_step_dt(1.0 / 60.0)
        .build_ui_state(
            |ui, app: &mut MailApp| {
                let ctx = ui.ctx().clone();
                app.logic(&ctx);
                app.ui(ui);
            },
            app,
        );
    h.run_steps(3);
    let _ = h.state_mut().execute("ui.dismissReminder", json!({"all": true}));
    h.run_steps(3);
    h
}

fn click(h: &mut Window, pos: Pos2) {
    h.event(egui::Event::PointerMoved(pos));
    h.step();
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE });
        h.step();
    }
    h.run_steps(3);
}

/// The menu named `menu`, open on screen.
fn open(h: &mut Window, menu: &str) {
    let at = h.state().hit.rect("menuBar", hit_id(menu)).unwrap_or_else(|| panic!("no {menu} on the bar"));
    click(h, at.center());
    h.state().hit.rect("menuPopup", 0).unwrap_or_else(|| panic!("{menu} did not open"));
}

/// Every command the bar holds, submenus included.
fn commands(menus: &[MenuBar]) -> Vec<&'static str> {
    let mut out = Vec::new();
    for menu in menus {
        out.extend(here(&menu.entries));
    }
    out
}

/// The commands held by a menu or a submenu.
fn here(entries: &[Entry]) -> Vec<&'static str> {
    let mut out = Vec::new();
    for entry in entries {
        match entry {
            Entry::Item(item) => {
                if let Some((command, _)) = &item.command {
                    out.push(*command);
                }
            }
            Entry::Run { command, .. } => out.push(command),
            Entry::Sub { entries, .. } => out.extend(here(entries)),
            Entry::Line => {}
        }
    }
    out
}

#[test]
fn the_menus_stand_where_the_ribbon_was() {
    let h = window("menus");
    for menu in ["File", "Edit", "View", "Tools", "Help"] {
        assert!(h.state().hit.rect("menuBar", hit_id(menu)).is_some(), "{menu} is not on the bar");
    }
    assert!(h.state().hit.rect("ribbonTab", hit_id("Home")).is_none(), "no row of tabs when the ribbon is off");
    assert!(h.state().hit.rect("ribbonBand", 0).is_none(), "no band of buttons either");
    assert!(h.state().hit.rect("ribbonSearch", 0).is_some(), "Search commands stays at the end of the bar");
    // The other layouts stand as they always did.
    let classic = window("classic");
    assert!(classic.state().hit.rect("menuBar", hit_id("File")).is_none(), "the classic ribbon keeps its own tabs");
    assert!(classic.state().hit.rect("ribbonTab", hit_id("Home")).is_some());
}

#[test]
fn the_menus_hold_every_command_the_ribbon_has() {
    let app = window("menus").into_state();
    let in_bar = commands(&bar(&app));
    let mut on_ribbon = Vec::new();
    for tab in tabs(&app) {
        if tab == "File" {
            continue;
        }
        for item in describe_tab(&app, tab).items() {
            if let Some((command, _)) = &item.command {
                on_ribbon.push(*command);
            }
        }
    }
    for command in on_ribbon {
        assert!(in_bar.contains(&command), "{command} is on the ribbon but in no menu");
    }
}

#[test]
fn the_bar_follows_the_module_in_front() {
    let mut app = window("menus").into_state();
    let mail = commands(&bar(&app));
    app.execute("view.calendar", json!({})).unwrap();
    let calendar = commands(&bar(&app));
    assert!(mail.contains(&"mail.reply"), "mail's menus hold Reply");
    assert!(calendar.contains(&"calendar.new"), "the calendar's hold a new appointment");
    assert_ne!(mail, calendar, "the bar is the window's, not a fixed list");
}

#[test]
fn a_menu_item_runs_the_command_its_ribbon_button_runs() {
    let mut h = window("menus");
    open(&mut h, "View");
    let messages = h.state().hit.rect("menuSub", hit_id("Messages")).unwrap_or_else(|| panic!("View has no Messages"));
    click(&mut h, messages.center());
    let item = h.state().hit.rect("menuItem", hit_id("Tighter Spacing")).unwrap_or_else(|| panic!("Messages has no Tighter Spacing"));
    click(&mut h, item.center());
    assert!(h.state().session.prefs.tight_spacing, "the menu did what the ribbon's button does");
    // The command still means the same thing with the ribbon gone.
    h.state_mut().execute("view.density", json!({"value": false})).unwrap();
    assert!(!h.state().session.prefs.tight_spacing);
}

#[test]
fn the_controls_under_a_ribbon_button_are_a_submenu() {
    let mut h = window("menus");
    let original = h.state_mut().session.rows().first().map(|r| r.id).unwrap();
    let subject = h.state().session.mailbox.message(original).unwrap().subject.clone();
    h.state_mut().execute("mail.select", json!({"id": original})).unwrap();
    h.run_steps(3);
    open(&mut h, "Edit");
    let respond = h.state().hit.rect("menuSub", hit_id("Respond")).unwrap_or_else(|| panic!("Edit has no Respond"));
    click(&mut h, respond.center());
    let as_new = h.state().hit.rect("menuItem", hit_id("Edit as New Message")).unwrap_or_else(|| panic!("Respond has no Edit as New Message"));
    click(&mut h, as_new.center());
    let opened = h.state().session.compose.as_ref().expect("Edit as New Message opened a message");
    assert_eq!(opened.subject, subject, "it is the message, opened afresh");
    assert!(h.state().session.mailbox.message(original).is_some(), "the original is still in the mailbox");
    assert_eq!(h.state().session.mailbox.message(original).unwrap().subject, subject, "and as it was");
}

#[test]
fn the_file_menu_opens_the_pages_the_file_tab_does() {
    let mut h = window("menus");
    let pages: Vec<String> = bar(h.state())
        .iter()
        .filter(|m| m.title == "File")
        .flat_map(|m| m.entries.iter())
        .filter_map(|e| match e {
            Entry::Run { command, params, .. } if *command == "ui.backstage" => params.get("page").and_then(Value::as_str).map(String::from),
            _ => None,
        })
        .collect();
    for page in ["info", "open", "options", "signatures", "about"] {
        assert!(pages.iter().any(|p| p == page), "File holds the page {page} the File tab has");
    }
    open(&mut h, "File");
    let options = h.state().hit.rect("menuItem", hit_id("Options")).unwrap_or_else(|| panic!("File has no Options"));
    click(&mut h, options.center());
    assert!(h.state().ui.backstage, "File › Options came up");
    assert_eq!(h.state().ui.backstage_page, "options");
}

#[test]
fn the_layout_menu_switches_back_to_the_ribbon() {
    let mut h = window("menus");
    open(&mut h, "View");
    let layout = h.state().hit.rect("menuSub", hit_id("Layout")).unwrap_or_else(|| panic!("View has no Layout"));
    click(&mut h, layout.center());
    let ribbon = h.state().hit.rect("menuSub", hit_id("ribbonLayout")).unwrap_or_else(|| panic!("Layout has no Ribbon Layout"));
    click(&mut h, ribbon.center());
    let classic = h.state().hit.rect("menuItem", hit_id("Classic Ribbon")).unwrap_or_else(|| panic!("Ribbon Layout has no Classic Ribbon"));
    click(&mut h, classic.center());
    assert_eq!(h.state().ui.ribbon_mode, Mode::Classic, "the bar gave the ribbon back");
    assert!(h.state().hit.rect("ribbonTab", hit_id("Home")).is_some(), "its tabs are on screen again");
    assert!(h.state().hit.rect("menuBar", hit_id("File")).is_none(), "the bar is gone with it");
}

#[test]
fn options_general_offers_the_bar() {
    let mut h = window("simplified");
    h.state_mut().execute("ui.backstage", json!({"value": true, "page": "options"})).unwrap();
    h.run_steps(4);
    let row = h.state().hit.rect("optionRibbon", 0).expect("File › Options › General has a Ribbon row");
    click(&mut h, row.center());
    h.run_steps(3);
    let choice = h.get_by_label("Classic Menus").rect().center();
    click(&mut h, choice);
    h.run_steps(4);
    assert_eq!(h.state().ui.ribbon_mode, Mode::Menus, "the choice took the ribbon away");
    // Backstage is the window while it is open; the bar is the window's own top.
    h.state_mut().execute("ui.backstage", json!({"value": false})).unwrap();
    h.run_steps(4);
    assert!(h.state().hit.rect("menuBar", hit_id("File")).is_some(), "the bar came up in its place");
}

#[test]
fn the_choice_is_kept_with_the_other_view_choices() {
    let mut a = window("classic").into_state();
    a.execute("ui.ribbonMode", json!({"value": "menus"})).unwrap();
    let saved: crate::UiState = serde_json::from_value(serde_json::to_value(a.prefs()).unwrap()).unwrap();
    let mut b = window("simplified").into_state();
    b.apply_prefs(saved);
    assert_eq!(b.ui.ribbon_mode, Mode::Menus);
    // A value the window knows is read back; one it doesn't falls back to the default rather than
    // discarding the rest of the file.
    let kept: crate::UiState = serde_json::from_str("{\"ribbonMode\":\"menus\"}").unwrap();
    assert_eq!(kept.ribbon_mode, Mode::Menus);
    let odd: crate::UiState = serde_json::from_str("{\"ribbonMode\":\"ribbonless\"}").unwrap();
    assert_eq!(odd.ribbon_mode, Mode::Simplified);
}

/// The commands held by one menu of the bar for `tabs`.
fn menu_commands(app: &MailApp, tabs: &[&'static str], menu: &str) -> Vec<&'static str> {
    bar_for(app, tabs).iter().filter(|m| m.title == menu).flat_map(|m| here(&m.entries)).collect()
}

#[test]
fn each_group_stands_under_the_menu_its_work_is() {
    let app = window("menus").into_state();
    let all = menu_commands(&app, &tabs(&app), "File");
    assert!(all.contains(&"mail.new"), "a new message is File's");
    assert!(all.contains(&"file.save"), "keeping the mailbox is File's");
    assert!(all.contains(&"file.print"), "printing what is in front is File's");
    let view = menu_commands(&app, &tabs(&app), "View");
    assert!(view.contains(&"view.density"), "how the list reads is View's");
    let tools = menu_commands(&app, &tabs(&app), "Tools");
    assert!(tools.contains(&"ui.sync"), "Send/Receive is Tools'");
    assert!(tools.contains(&"sync.offline"), "working offline is Tools'");
    assert!(menu_commands(&app, &tabs(&app), "Edit").contains(&"mail.delete"), "deleting a message is Edit's");
    assert!(!all.contains(&"mail.delete"), "but not File's");
    assert!(menu_commands(&app, &tabs(&app), "Help").contains(&"ui.dialog"), "About is Help's");
    // A message being written brings Insert and Format to the bar.
    let tabs = crate::windows::compose_window::TABS;
    assert!(menu_commands(&app, &tabs, "Insert").contains(&"ui.attach"), "attaching a file is Insert's");
    assert!(menu_commands(&app, &tabs, "Format").contains(&"compose.formatPlain"), "plain text is Format's");
}

#[test]
fn a_message_written_in_a_window_of_its_own_has_the_bar_too() {
    let mut h = window("menus");
    h.state_mut().execute("mail.new", json!({"to": "maya@lumen.example", "subject": "Atlas figures"})).unwrap();
    h.state_mut().execute("compose.popOut", json!({})).unwrap();
    h.run_steps(6);
    let window = h.state().windows.of_compose(h.state().session.compose_id().unwrap()).unwrap();
    for menu in ["File", "Insert", "Format", "Tools"] {
        assert!(h.state().hit.rect_in(window, "menuBar", hit_id(menu)).is_some(), "the window's bar holds {menu}");
    }
    assert!(h.state().hit.rect_in(window, "ribbonBand", 0).is_none(), "no ribbon in the window either");
    let in_bar = commands(&bar_for(h.state(), &crate::windows::compose_window::TABS));
    assert!(in_bar.contains(&"ui.attach"), "Insert holds Attach File");
    assert!(in_bar.contains(&"compose.formatPlain"), "Format holds Plain Text");
    assert!(!in_bar.contains(&"compose.send"), "Send stands beside the lines, not in the bar");
    assert!(!in_bar.contains(&"compose.popOut"), "it is already in a window of its own");
}

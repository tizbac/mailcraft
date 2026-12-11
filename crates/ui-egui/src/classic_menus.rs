// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The classic menu bar that stands in place of the ribbon when the ribbon is turned off
//! (`ui.ribbonMode` = "menus", File › Options or View › Layout): File, Edit, View, Insert,
//! Format, Tools and Help, holding the commands the ribbon's tabs describe. Each group of a tab
//! is a section of a menu, and the controls that hang under a ribbon button are its submenu, as
//! they are under its `▾`.
//!
//! Nothing here is a new behaviour: every entry runs a command of the registry by id, the same one
//! the ribbon's button runs, so the keys, the command line, the control channel and an agent reach
//! exactly what the menu does.

use egui::{Align2, Margin, Panel, Popup, Sense, Ui, vec2};
use serde_json::{Value, json};

use crate::MailApp;
use crate::ribbon::{Group, Item, Size, describe_tab, hit_id, menu_contents, tabs};
use crate::theme::{Tokens, regular, semibold};
use crate::widgets::{self};

/// The height of the bar, the same as the ribbon's row of tabs.
const BAR_H: f32 = 30.0;
/// The size of a menu's name.
const BAR_SIZE: f32 = 12.0;
/// The room at each end of a menu's name.
const PAD: f32 = 12.0;
/// The width of a menu's rows.
const ITEM_W: f32 = 190.0;

/// The menus of the bar, in the order they stand. A window whose ribbon has no groups for a menu
/// leaves it out: the main window has no Insert or Format, a message being written has both.
pub const MENUS: [&str; 7] =
    [tl_later!("File"), tl_later!("Edit"), tl_later!("View"), tl_later!("Insert"), tl_later!("Format"), tl_later!("Tools"), tl_later!("Help")];

/// One entry of a menu: a control of the ribbon, a command the bar names for itself, a section of
/// its own, or the line between sections.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Entry {
    Item(Item),
    Run { label: &'static str, command: &'static str, params: Value },
    Sub { label: &'static str, entries: Vec<Entry> },
    Line,
}

/// A menu of the bar: its name and what is in it.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct MenuBar {
    pub title: &'static str,
    pub entries: Vec<Entry>,
}

/// Which menu of the bar a group of the ribbon belongs to. A group the bar has no name for stands
/// under Edit, where the work on what is in front is.
fn menu_of(group: &str) -> &'static str {
    match group {
        // What the mailbox is, and what goes out of it.
        "New" | "Draft" | "Export" | "Save to Computer" | "Send" => "File",
        "Current View" | "Layout" | "Messages" | "Arrangement" | "Search" | "Window" | "Go To" | "Favorites" | "Arrange" | "Calendar" => "View",
        "Include" | "Tables" | "Illustrations" | "Links" | "Text" | "Symbols" => "Insert",
        "Basic Text" | "Format" | "Font" | "Paragraph" | "Styles" => "Format",
        "Send & Receive" | "Send/Receive" | "Accounts" | "Preferences" | "Encrypt" | "Tracking" | "More Options" | "Proofing" | "Accessibility"
        | "Language" | "Share" | "Properties" | "Names" => "Tools",
        "Help" => "Help",
        _ => "Edit",
    }
}

/// A ribbon group as menu entries: a group of one control is that control, a group of several is a
/// menu of its own, and the controls under a button hang under it.
fn entries(group: &Group) -> Vec<Entry> {
    let shown: Vec<&Item> = group.items.iter().filter(|i| i.size != Size::Hidden).collect();
    if shown.len() < 2 {
        return shown.into_iter().map(|i| Entry::Item(i.clone())).collect();
    }
    let mut sub = Vec::new();
    for item in &shown {
        let under: Vec<Item> = group.items.iter().filter(|u| u.under == Some(item.key)).cloned().collect();
        if under.is_empty() {
            sub.push(Entry::Item((*item).clone()));
        } else {
            let mut inner = vec![Entry::Item((*item).clone())];
            inner.extend(under.into_iter().map(Entry::Item));
            sub.push(Entry::Sub { label: item.label, entries: inner });
        }
    }
    vec![Entry::Sub { label: group.title, entries: sub }]
}

/// The whole bar, as the window stands.
pub(crate) fn bar(app: &MailApp) -> Vec<MenuBar> {
    bar_for(app, &tabs(app))
}

/// The bar for the tabs `tabs`: every group of each of them, in the order the ribbon describes it,
/// with the pages of Backstage and the mailbox's save under File. Two tabs of one window may name
/// the same group — a message's ribbon puts Clipboard on its Message tab and on its Format Text
/// tab — and they stand as one section.
pub(crate) fn bar_for(app: &MailApp, tabs: &[&'static str]) -> Vec<MenuBar> {
    // The composer in a window of its own keeps Send beside its lines and Pop Out at its top, so
    // they are not in its bar either, as they are not in its ribbon. The main window's ribbon does
    // hold Send, under its Message tab.
    let its_own_window = tabs.contains(&"Message") && !tabs.contains(&"Home");
    let elsewhere = |item: &Item| item.command.as_ref().is_none_or(|(id, _)| !matches!(*id, "compose.popOut" | "compose.send"));
    let mut groups: Vec<Group> = Vec::new();
    for tab in tabs {
        if *tab == "File" {
            continue;
        }
        for mut group in describe_tab(app, tab).groups {
            if its_own_window {
                group.items.retain(elsewhere);
            }
            if group.items.is_empty() {
                continue;
            }
            match groups.iter_mut().find(|kept| kept.title == group.title) {
                Some(kept) => {
                    for item in group.items {
                        if !kept.items.iter().any(|have| have.key == item.key) {
                            kept.items.push(item);
                        }
                    }
                }
                None => groups.push(group),
            }
        }
    }
    let mut menus: Vec<MenuBar> = MENUS.iter().map(|t| MenuBar { title: t, entries: Vec::new() }).collect();
    for group in groups {
        let Some(i) = MENUS.iter().position(|m| *m == menu_of(group.title)) else { continue };
        let menu = &mut menus[i];
        if !menu.entries.is_empty() {
            menu.entries.push(Entry::Line);
        }
        menu.entries.extend(entries(&group));
    }
    // File: the pages of Backstage and the mailbox's own save, which the ribbon reaches through
    // the File tab rather than through a button.
    menus[0].entries.extend([
        Entry::Line,
        Entry::Run { label: tl_later!("Open & Export…"), command: "ui.backstage", params: json!({"value": true, "page": "open"}) },
        Entry::Run { label: tl_later!("Save Mailbox"), command: "file.save", params: json!({}) },
        Entry::Run { label: tl_later!("Print…"), command: "file.print", params: json!({}) },
        Entry::Line,
        Entry::Run { label: tl_later!("Info"), command: "ui.backstage", params: json!({"value": true, "page": "info"}) },
        Entry::Run { label: tl_later!("Options"), command: "ui.backstage", params: json!({"value": true, "page": "options"}) },
        Entry::Run { label: tl_later!("Signatures…"), command: "ui.backstage", params: json!({"value": true, "page": "signatures"}) },
        Entry::Run { label: tl_later!("About UltraGPWare"), command: "ui.backstage", params: json!({"value": true, "page": "about"}) },
    ]);
    menus.retain(|m| !m.entries.is_empty());
    menus
}

/// The bar in place of the ribbon's tabs and its band, with Search commands at its right end.
pub(crate) fn show(app: &mut MailApp, ui: &mut Ui) {
    draw(app, ui, &bar(app));
}

/// The bar for a window of its own, whose ribbon has `tabs` rather than the window's.
pub(crate) fn show_for(app: &mut MailApp, ui: &mut Ui, tabs: &[&'static str]) {
    draw(app, ui, &bar_for(app, tabs));
}

fn draw(app: &mut MailApp, ui: &mut Ui, menus: &[MenuBar]) {
    let t = Tokens::get(ui.ctx());
    Panel::top(egui::Id::unique("classic-menus"))
        .exact_size(BAR_H)
        .show_separator_line(false)
        .frame(egui::Frame::NONE.fill(t.tab_strip).inner_margin(Margin { left: 8, right: 10, top: 0, bottom: 0 }))
        .show(ui, |ui| {
            ui.horizontal_centered(|ui| {
                ui.spacing_mut().item_spacing = vec2(2.0, 0.0);
                for menu in menus {
                    let shown = tl!(menu.title);
                    let text_w = ui.ctx().fonts_mut(|f| f.layout_no_wrap(shown.to_string(), semibold(BAR_SIZE), t.text).size().x);
                    let (r, resp) = ui.allocate_exact_size(vec2(text_w + 2.0 * PAD, BAR_H), Sense::click());
                    app.hit.add("menuBar", hit_id(menu.title), r);
                    // The name of the menu for a screen reader, and for a test looking for it.
                    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, shown));
                    if resp.hovered() {
                        ui.painter().rect_filled(r.shrink2(vec2(2.0, 4.0)), f32::from(t.control_radius).min(4.0), t.hover);
                    }
                    ui.painter().text(r.center(), Align2::CENTER_CENTER, shown, regular(BAR_SIZE), t.text);
                    if let Some(popup) = Popup::menu(&resp).show(|ui| {
                        ui.set_min_width(ITEM_W);
                        for entry in &menu.entries {
                            show_entry(ui, app, entry);
                        }
                    }) {
                        app.hit.add("menuPopup", 0, popup.response.rect);
                    }
                }
                // Search every command by name, as the ribbon's row of tabs keeps it.
                if ui.available_width() > 60.0 {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let label = tl!("Search commands");
                        let resp = widgets::icon_text_button(ui, "search", label, true);
                        app.hit.add("ribbonSearch", 0, resp.rect);
                        if resp.clicked() {
                            let _ = app.run("ui.dialog", json!({"name": "commands"}));
                        }
                    });
                }
            });
        });
}

/// One entry of an open menu.
fn show_entry(ui: &mut Ui, app: &mut MailApp, entry: &Entry) {
    match entry {
        Entry::Line => {
            ui.separator();
        }
        Entry::Run { label, command, params } => {
            row(ui, app, label, command, params.clone(), false);
        }
        Entry::Item(item) => show_item(ui, app, item),
        Entry::Sub { label, entries } => {
            let inner = ui.menu_button(tl!(label), |ui| {
                ui.set_min_width(ITEM_W);
                for e in entries {
                    show_entry(ui, app, e);
                }
            });
            app.hit.add("menuSub", hit_id(label), inner.response.rect);
        }
    }
}

fn show_item(ui: &mut Ui, app: &mut MailApp, item: &Item) {
    let name = item.name();
    match (&item.command, item.menu) {
        (Some((command, params)), _) => row(ui, app, &name, command, params.clone(), item.checked),
        (None, Some(menu)) => {
            let inner = ui.menu_button(&name, |ui| {
                ui.set_min_width(ITEM_W);
                menu_contents(ui, app, menu);
            });
            app.hit.add("menuSub", hit_id(item.key), inner.response.rect);
        }
        (None, None) if item.pending => {
            let resp = ui.add_enabled(false, egui::Button::new(&name).min_size(vec2(ITEM_W, 0.0)));
            app.hit.add("menuItem", hit_id(item.key), resp.rect);
            resp.on_hover_text(tl!("Pending development"));
        }
        (None, None) => {}
    }
}

/// A row of an open menu that runs `command`, marked when it is the choice of several, and
/// recorded in the hit map so a test or the control channel can find it by its name.
fn row(ui: &mut Ui, app: &mut MailApp, label: &str, command: &str, params: Value, checked: bool) {
    let sc = crate::widgets::shortcut_text(app, command);
    let enabled = app.enabled(command);
    // An invisible mark keeps every row of a menu aligned with the ones that are checked.
    let mark = egui::RichText::new("✓");
    let mark = if checked { mark } else { mark.color(egui::Color32::TRANSPARENT) };
    let resp = ui.add_enabled(enabled, egui::Button::new((mark, tl!(label))).shortcut_text(sc).selected(checked).min_size(vec2(ITEM_W, 0.0)));
    app.hit.add("menuItem", hit_id(label), resp.rect);
    if resp.clicked() {
        let _ = app.run(command, params);
        ui.close();
    }
}

// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Calendars over Exchange Web Services ([MS-OXWSCORE], [MS-OXWSCAL]): `FindFolder`, `FindItem`,
//! `CreateItem`, `UpdateItem` and `DeleteItem`.
//!
//! The shapes are the service's own: a calendar item is a `t:CalendarItem`. What is read goes into
//! the model's own remote shape ([`RemoteEvent`]) so that the engine merges it exactly as a
//! Microsoft account's calendar is merged.
//!
//! **What the server says is hostile.** Every text is cut as it is read, every list is capped,
//! every id is held to what an id may be, and a folder or item that can't be read is passed over
//! rather than taken for something else. Nothing here runs, fetches or follows anything.
//!
//! A folder is read in the mailbox the request names (a shared mailbox open under the account):
//! `t:DistinguishedFolderId` carries a `t:Mailbox` and every item is then read in that mailbox
//! with the owner's own sign-in.

use mailcraft_model::remote::{RemoteContact, RemoteEvent, RemoteEventKind};
use mailcraft_model::remote_tasks::{RemoteTask, RemoteTaskList};
use mailcraft_model::{Address, Attendee, Freq, Importance, Labeled, PostalAddress, Recurrence, Response, ResponseOptions, ShowAs};
use mailcraft_time::{Date, DateTime, Timestamp, Weekday};

use crate::error::Error;
use crate::folder::FolderInfo;
use crate::reply::Reply;
use crate::soap::{Element, MESSAGES, TYPES};
use crate::xml::Node;

/// The most items one page asks for.
pub const MAX_PAGE: u32 = 512;
/// The longest text kept in a field that is one line, in characters.
const MAX_LINE: usize = 500;
/// The longest description or note kept: as much as the mailbox keeps.
const MAX_TEXT: usize = 100_000;
const MAX_PEOPLE: usize = 500;
/// Most people a meeting is forwarded to at once.
pub(crate) const MAX_FORWARD: usize = 100;
const MAX_CATEGORIES: usize = 50;
const MAX_CATEGORY: usize = 255;

/// The folder class of a calendar.
pub const CALENDAR_CLASS: &str = "IPF.Appointment";
/// Most entries taken from one dictionary a contact or a to-do carries.
const MAX_ENTRIES: usize = 1_000;

/// Which kind of item a folder holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// Calendar items (appointments and meetings).
    Calendar,
    /// Contacts.
    Contacts,
    /// To-dos.
    Tasks,
}

impl Kind {
    /// The folder class the service gives a folder of this kind.
    pub fn class(self) -> &'static str {
        match self {
            Self::Calendar => CALENDAR_CLASS,
            Self::Contacts => "IPF.Contact",
            Self::Tasks => "IPF.Task",
        }
    }

    /// The distinguished name of the account's default folder of this kind.
    pub fn distinguished(self) -> crate::folder::DistinguishedFolder {
        match self {
            Self::Calendar => crate::folder::DistinguishedFolder::Calendar,
            Self::Contacts => crate::folder::DistinguishedFolder::Contacts,
            Self::Tasks => crate::folder::DistinguishedFolder::Tasks,
        }
    }

    /// The schema's name for the default folder of this kind.
    fn default_folder(self) -> &'static str {
        match self {
            Self::Calendar => "calendar",
            Self::Contacts => "contacts",
            Self::Tasks => "tasks",
        }
    }
}

/// One item a `FindItem` brought.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Item {
    /// A calendar item.
    Event(Box<RemoteEvent>),
    /// A contact.
    Contact(Box<RemoteContact>),
    /// A to-do.
    Task(Box<RemoteTask>),
}

/// A page of a calendar folder's items.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct ItemsPage {
    /// The items of the page.
    pub items: Vec<Item>,
    /// This page reaches the end (`IncludesLastItemInRange`).
    pub last: bool,
    /// How many items the server put in the page, read or not: what the next page's offset moves
    /// by, so that an item that can't be read is neither read twice nor ends the listing.
    pub listed: usize,
}

impl std::fmt::Debug for ItemsPage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ItemsPage").field("items", &self.items.len()).field("last", &self.last).finish()
    }
}

/// The request `FindItem` for a folder, with all of an item's properties.
#[derive(Clone, PartialEq, Eq)]
pub struct FindItems {
    kind: Kind,
    folder: String,
    /// A calendar stretch (from, up to), as instants: read as a `CalendarView`.
    view: Option<(Timestamp, Timestamp)>,
    offset: u32,
    max: u32,
    /// Ask for no properties beyond the shape's own: a server that answers a calendar view of
    /// another mailbox's folder with nothing when it is asked for added properties (Grommunio
    /// does) still gives the items.
    plain: bool,
    /// The mailbox whose default calendar an empty `folder` is (a shared mailbox's address).
    mailbox: String,
    /// Only the item that carries this mark ([`RemoteEvent::token`]), anywhere in the folder.
    marked: Option<String>,
}

impl std::fmt::Debug for FindItems {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FindItems").field("kind", &self.kind).field("view", &self.view.is_some()).field("offset", &self.offset).finish()
    }
}

impl FindItems {
    /// Reads `max` items of `kind` from `folder` (its server id; empty: the account's default
    /// folder of that kind) from `offset`.
    pub fn new(kind: Kind, folder: &str, offset: u32, max: u32) -> Self {
        Self { kind, folder: folder.to_owned(), view: None, offset, max: max.clamp(1, MAX_PAGE), plain: false, mailbox: String::new(), marked: None }
    }

    /// An empty folder is the default calendar of `mailbox` (a shared mailbox's address).
    #[must_use]
    pub fn in_mailbox(mut self, mailbox: &str) -> Self {
        mailbox.trim().clone_into(&mut self.mailbox);
        self
    }

    /// Only the item that carries `token`, wherever in the folder it is: a new event whose
    /// making may have reached the server is looked for so, and not made twice.
    #[must_use]
    pub fn marked(mut self, token: &str) -> Self {
        self.marked = Some(token.to_owned());
        self.view = None;
        self.offset = 0;
        self
    }

    /// Asks for nothing beyond `BaseShape` (for a folder of another mailbox, where a server may
    /// answer an added property with an empty page).
    #[must_use]
    pub fn plain(mut self) -> Self {
        self.plain = true;
        self
    }

    /// Reads the calendar stretch `from` to `to` instead of a page: a `CalendarView` expands a
    /// recurring series into the occurrences that fall in it.
    #[must_use]
    pub fn view(mut self, from: Timestamp, to: Timestamp) -> Self {
        self.view = Some((from, to.max(from.saturating_add(1))));
        self.offset = 0;
        self
    }

    /// The operation as the schema has it. A list gives a summary of each item, never its body,
    /// its people or its rule (Exchange Server refuses those in `FindItem`,
    /// `ErrorInvalidPropertyForOperation`): only what tells the items apart and where they fall.
    /// The rest comes with [`GetCalendarItems`].
    pub fn element(&self) -> Element {
        // (A calendar lists what tells its items apart and where they fall; the rest comes whole
        // with `GetCalendarItems`. A contact or a to-do is read whole here: it is small.)
        let (base, fields): (&str, &[&str]) = match self.kind {
            Kind::Calendar => ("IdOnly", &LIST_FIELDS),
            Kind::Contacts => ("AllProperties", &CONTACT_FIELDS),
            Kind::Tasks => ("AllProperties", &TASK_FIELDS),
        };
        let mut shape = Element::new("m:ItemShape").child(Element::new("t:BaseShape").text(base));
        if !self.plain && !fields.is_empty() {
            shape = shape.child(
                fields.iter().fold(Element::new("t:AdditionalProperties"), |list, uri| list.child(Element::new("t:FieldURI").attr("FieldURI", uri))),
            );
        }
        let page = match self.view {
            Some((from, to)) => Element::new("m:CalendarView")
                .attr("StartDate", &mailcraft_time::format_iso_utc(from))
                .attr("EndDate", &mailcraft_time::format_iso_utc(to))
                .attr("MaxEntriesReturned", &self.max.to_string()),
            None => Element::new("m:IndexedPageItemView")
                .attr("MaxEntriesReturned", &self.max.to_string())
                .attr("Offset", &self.offset.to_string())
                .attr("BasePoint", "Beginning"),
        };
        let folder = folder_element(self.kind, &self.folder, &self.mailbox);
        let mut find = Element::new("m:FindItem").attr("Traversal", "Shallow").child(shape).child(page);
        if let Some(token) = &self.marked {
            let constant = Element::new("t:FieldURIOrConstant").child(Element::new("t:Constant").attr("Value", token));
            find = find.child(Element::new("m:Restriction").child(Element::new("t:IsEqualTo").child(token_uri()).child(constant)));
        }
        find.child(Element::new("m:ParentFolderIds").child(folder))
    }

    /// The server's answer.
    pub fn answer(&self, reply: &Reply) -> Result<ItemsPage, Error> {
        let messages = reply.messages("FindItem")?;
        let [message] = messages.as_slice() else { return Err(Error::Unexpected) };
        let node = message.ok()?;
        let root = node.child_in(MESSAGES, "RootFolder").ok_or(Error::Unexpected)?;
        let mut page = ItemsPage::default();
        if let Some(items) = root.child_in(TYPES, "Items") {
            for item in &items.children {
                if *item.namespace != *TYPES {
                    continue;
                }
                page.listed = page.listed.saturating_add(1);
                let read = match self.kind {
                    Kind::Calendar => read_listed(item).map(|event| Item::Event(Box::new(event))),
                    Kind::Contacts => read_contact(item).map(|contact| Item::Contact(Box::new(contact))),
                    Kind::Tasks => read_task(item).map(|task| Item::Task(Box::new(task))),
                };
                if let Some(read) = read {
                    page.items.push(read);
                }
            }
        }
        page.last = root.attribute("IncludesLastItemInRange").is_none_or(|last| !last.trim().eq_ignore_ascii_case("false"));
        Ok(page)
    }
}

/// What a list asks of each item: enough to tell it apart and place it.
const LIST_FIELDS: [&str; 6] =
    ["calendar:Start", "calendar:End", "calendar:IsAllDayEvent", "calendar:CalendarItemType", "calendar:UID", "item:LastModifiedTime"];

/// What a list asks of a contact beyond `AllProperties`, which leaves out the places, the site,
/// the birthday and the department (Grommunio's answer does). Never its body: a server refuses
/// `item:Body` in a `FindItem`, and [`GetItemBodies`] reads what was listed whole after.
const CONTACT_FIELDS: [&str; 7] = [
    "item:Categories",
    "item:LastModifiedTime",
    "contacts:PhysicalAddresses",
    "contacts:BusinessHomePage",
    "contacts:Birthday",
    "contacts:Department",
    "contacts:Nickname",
];

/// What a list asks of a to-do beyond `AllProperties`: whether it is done, and when. Never its
/// body, as for a contact ([`GetItemBodies`]).
const TASK_FIELDS: [&str; 6] =
    ["item:Categories", "item:ReminderIsSet", "item:ReminderDueBy", "item:LastModifiedTime", "task:IsComplete", "task:CompleteDate"];

/// What [`GetCalendarItems`] asks of each item beyond `AllProperties`: what a server leaves out of
/// it (Grommunio's leaves out the body and the people invited) and what is MailCraft's own.
const ITEM_FIELDS: [&str; 18] = [
    "item:Body",
    "item:Categories",
    "item:ReminderIsSet",
    "item:ReminderMinutesBeforeStart",
    "item:Sensitivity",
    "item:HasAttachments",
    "item:LastModifiedTime",
    "calendar:UID",
    "calendar:RequiredAttendees",
    "calendar:OptionalAttendees",
    "calendar:StartTimeZone",
    "calendar:EndTimeZone",
    "calendar:OriginalStart",
    "calendar:Recurrence",
    "calendar:IsResponseRequested",
    "calendar:AllowNewTimeProposal",
    "calendar:MyResponseType",
    "calendar:IsCancelled",
];

/// Most items one `GetItem` asks for: with notes of up to [`MAX_TEXT`] characters each, an
/// answer stays well within what one answer may weigh.
pub const GET_BATCH: usize = 25;

/// What a server gave of one item asked for whole.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Got {
    /// The item.
    Item(Box<RemoteEvent>),
    /// There is no such item (`ErrorItemNotFound`).
    Gone,
    /// It couldn't be read: any other answer.
    Failed,
}

impl Got {
    /// The item, when it was read.
    pub fn event(self) -> Option<RemoteEvent> {
        match self {
            Got::Item(event) => Some(*event),
            Got::Gone | Got::Failed => None,
        }
    }
}

/// `GetItem` of calendar items, whole: at most [`GET_BATCH`] to a request.
#[derive(Clone, PartialEq, Eq)]
pub struct GetCalendarItems {
    ids: Vec<String>,
}

impl std::fmt::Debug for GetCalendarItems {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GetCalendarItems").field("ids", &self.ids.len()).finish()
    }
}

impl GetCalendarItems {
    /// The first [`GET_BATCH`] of `ids` that can be ids.
    pub fn new(ids: &[String]) -> Self {
        Self { ids: ids.iter().filter(|id| crate::folder::valid_id(id)).take(GET_BATCH).cloned().collect() }
    }

    /// The ids asked for, in order.
    pub fn ids(&self) -> &[String] {
        &self.ids
    }

    /// The operation as the schema has it.
    pub fn element(&self) -> Element {
        let listed =
            ITEM_FIELDS.iter().fold(Element::new("t:AdditionalProperties"), |list, uri| list.child(Element::new("t:FieldURI").attr("FieldURI", uri)));
        let shape = Element::new("m:ItemShape")
            .child(Element::new("t:BaseShape").text("AllProperties"))
            .child(Element::new("t:BodyType").text("Text"))
            .child(listed.child(token_uri()));
        let ids = self.ids.iter().fold(Element::new("m:ItemIds"), |list, id| list.child(Element::new("t:ItemId").attr("Id", id)));
        Element::new("m:GetItem").child(shape).child(ids)
    }

    /// Each item asked for, in order: one the server answered with an error for fails alone.
    pub fn answer(&self, reply: &Reply) -> Result<Vec<Got>, Error> {
        let messages = reply.messages("GetItem")?;
        let mut out: Vec<Got> = messages
            .iter()
            .take(self.ids.len())
            .map(|message| match message.ok() {
                Ok(node) => node
                    .child_in(MESSAGES, "Items")
                    .and_then(|items| items.children.iter().find(|c| *c.namespace == *TYPES))
                    .and_then(read_calendar)
                    .map_or(Got::Failed, |event| Got::Item(Box::new(event))),
                Err(Error::Server(crate::error::ResponseCode::ItemNotFound)) => Got::Gone,
                Err(_) => Got::Failed,
            })
            .collect();
        // (A server that answers for fewer than were asked: the rest are unread.)
        out.resize(self.ids.len(), Got::Failed);
        Ok(out)
    }
}

/// `GetItem` of an item's body alone — a contact's notes, a to-do's details: at most
/// [`GET_BATCH`] to a request. A list never carries a body (a server refuses `item:Body` in a
/// `FindItem`), so what was listed is read whole with this afterwards.
#[derive(Clone, PartialEq, Eq)]
pub struct GetItemBodies {
    ids: Vec<String>,
}

impl std::fmt::Debug for GetItemBodies {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GetItemBodies").field("ids", &self.ids.len()).finish()
    }
}

impl GetItemBodies {
    /// The first [`GET_BATCH`] of `ids` that can be ids.
    pub fn new(ids: &[String]) -> Self {
        Self { ids: ids.iter().filter(|id| crate::folder::valid_id(id)).take(GET_BATCH).cloned().collect() }
    }

    /// The ids asked for, in order.
    pub fn ids(&self) -> &[String] {
        &self.ids
    }

    /// The operation as the schema has it.
    pub fn element(&self) -> Element {
        let listed = Element::new("t:AdditionalProperties").child(Element::new("t:FieldURI").attr("FieldURI", "item:Body"));
        let shape = Element::new("m:ItemShape")
            .child(Element::new("t:BaseShape").text("AllProperties"))
            .child(Element::new("t:BodyType").text("Text"))
            .child(listed);
        let ids = self.ids.iter().fold(Element::new("m:ItemIds"), |list, id| list.child(Element::new("t:ItemId").attr("Id", id)));
        Element::new("m:GetItem").child(shape).child(ids)
    }

    /// Each body asked for, by the item's id: one the server answers with an error for, or leaves
    /// out, has no entry here (the item is then without a body, and nothing else of it is lost).
    pub fn answer(&self, reply: &Reply) -> Result<Vec<(String, String)>, Error> {
        let messages = reply.messages("GetItem")?;
        let mut out = Vec::new();
        for message in messages.iter().take(self.ids.len()) {
            let Ok(node) = message.ok() else { continue };
            let Some(item) = node.child_in(MESSAGES, "Items").and_then(|items| items.children.iter().find(|c| *c.namespace == *TYPES)) else {
                continue;
            };
            let Some((id, _)) = item_id(item) else { continue };
            out.push((id, body_text(item)));
        }
        Ok(out)
    }
}

/// An item as a list gives it: its id, and what the list says of it. One without its time
/// (a list that asked for nothing more) has none here; [`GetCalendarItems`] reads it whole.
fn read_listed(node: &Node) -> Option<RemoteEvent> {
    if !node.is(TYPES, "CalendarItem") {
        return None;
    }
    if node.child_in(TYPES, "Start").is_some() {
        return read_calendar(node);
    }
    let (id, change_key) = item_id(node)?;
    Some(RemoteEvent { id, change_key, ..RemoteEvent::default() })
}

/// `text` on one line, `most` characters at the most.
fn line(text: &str, most: usize) -> String {
    let mut out = String::new();
    for word in text.split(|c: char| c.is_whitespace() || c.is_control()).filter(|w| !w.is_empty()) {
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(word);
        if out.chars().count() >= most {
            break;
        }
    }
    out.chars().take(most).collect()
}

/// `text` with its control characters other than line breaks taken out and cut to `most`
/// characters: a description or a note keeps its lines.
fn text(text: &str, most: usize) -> String {
    text.chars().filter(|c| *c == '\n' || *c == '\t' || !c.is_control()).take(most).collect()
}

/// The text of a child element, trimmed.
fn child_text<'n>(node: &'n Node, name: &str) -> &'n str {
    node.child_in(TYPES, name).map_or("", |child| child.text.trim())
}

/// Whether a child element says true.
fn child_true(node: &Node, name: &str) -> bool {
    node.child_in(TYPES, name).is_some_and(|child| child.text.trim().eq_ignore_ascii_case("true"))
}

/// The first number a child element says.
fn child_number<T: std::str::FromStr>(node: &Node, name: &str) -> Option<T> {
    node.child_in(TYPES, name).and_then(|child| child.text.trim().parse().ok())
}

/// An instant a child element says.
fn child_time(node: &Node, name: &str) -> Option<Timestamp> {
    node.child_in(TYPES, name).and_then(|child| mailcraft_time::iso_to_timestamp(child.text.trim(), 0))
}

/// The day a date-time says, without its time or zone.
fn day_of(text: &str) -> Option<Date> {
    let text = text.trim();
    let mut parts = text.get(..10)?.split('-');
    let year = parts.next()?.parse().ok()?;
    let month = parts.next()?.parse().ok()?;
    let day = parts.next()?.parse().ok()?;
    Date::new(year, month, day)
}

/// The day of an all-day event whose `Start` is an instant: the day it is in its own zone when
/// its midnight is that instant there (`2026-11-22T23:00Z` for the 23rd in Europe), else the
/// nearest midnight; without a zone, the day the mailbox's own clock makes of it.
fn all_day_day(text: &str, zone: &str) -> Option<Date> {
    let instant = mailcraft_time::iso_to_timestamp(text, 0)?;
    if let Some(zone) = mailcraft_time::Zone::named(zone) {
        let wall = zone.wall(instant);
        if wall.seconds_of_day() == 0 {
            return Some(wall.date);
        }
        return Some(if wall.hour >= 12 { wall.date.add_days(1) } else { wall.date });
    }
    Some(DateTime::from_timestamp(instant, 0).date)
}

/// A child's day.
fn child_day(node: &Node, name: &str) -> Option<Date> {
    node.child_in(TYPES, name).and_then(|child| day_of(&child.text))
}

/// The name a `Mailbox` element gives, and its address when it is an SMTP one.
fn mailbox_of(node: &Node) -> Option<Address> {
    let name = line(child_text(node, "Name"), 256);
    let routing = node.child_in(TYPES, "RoutingType").map_or("SMTP", |n| n.text.trim());
    let email = if routing.eq_ignore_ascii_case("SMTP") { line(child_text(node, "EmailAddress"), 320) } else { String::new() };
    (!name.is_empty() || !email.is_empty()).then_some(Address { name, email })
}

/// A `t:Mailbox` or `t:SingleRecipient` element's `Mailbox`.
fn recipient(node: &Node) -> Option<Address> {
    if node.is(TYPES, "Mailbox") { mailbox_of(node) } else { node.child_in(TYPES, "Mailbox").and_then(mailbox_of) }
}

/// The one person of `Organizer`.
fn organizer(node: &Node) -> Option<Address> {
    node.child_in(TYPES, "Organizer").and_then(recipient)
}

/// The people in a recipient list (`RequiredAttendees`), with whether each is optional and what
/// they answered.
fn attendees(node: &Node, name: &str, optional: bool) -> Vec<Attendee> {
    let Some(list) = node.child_in(TYPES, name) else { return Vec::new() };
    list.children
        .iter()
        .take(MAX_PEOPLE)
        .filter_map(|holder| {
            let address = recipient(holder)?;
            let response = match holder.child_in(TYPES, "ResponseType").map_or("", |n| n.text.trim()) {
                "Accept" | "Accepted" => Response::Accepted,
                "Tentative" => Response::Tentative,
                "Decline" | "Declined" => Response::Declined,
                _ => Response::None,
            };
            Some(Attendee { address, optional, response })
        })
        .collect()
}

/// The categories a `Categories` element names.
fn categories(node: &Node) -> Vec<String> {
    let Some(list) = node.child_in(TYPES, "Categories") else { return Vec::new() };
    list.children.iter().take(MAX_CATEGORIES).map(|child| line(&child.text, MAX_CATEGORY)).filter(|name| !name.is_empty()).collect()
}

/// The body of an item as plain text.
fn body_text(node: &Node) -> String {
    if let Some(text_body) = node.child_in(TYPES, "TextBody")
        && !text_body.text.trim().is_empty()
    {
        return text(&text_body.text, MAX_TEXT);
    }
    let Some(body) = node.child_in(TYPES, "Body") else { return String::new() };
    let is_html = body.attribute("BodyType").is_some_and(|kind| kind.eq_ignore_ascii_case("HTML"));
    if is_html {
        // (The text of an HTML body is not read here: the engine's calendar keeps plain text, and
        // a message's HTML is nobody's to run. What plain text the server kept is above.)
        String::new()
    } else {
        text(&body.text, MAX_TEXT)
    }
}

/// Why an item's notes or people, as the server has them, can't be written back from what is
/// kept here (it keeps less than the server has): notes longer than are kept, or not in plain
/// text; somebody invited with no address that can be written back; more people than are kept.
/// `None` when they can.
pub fn not_kept_whole(node: &Node, notes: bool, people: bool) -> Option<&'static str> {
    if notes && let Some(body) = node.child_in(TYPES, "Body") {
        let html = body.attribute("BodyType").is_some_and(|kind| kind.eq_ignore_ascii_case("HTML"));
        if body.text_cut || body.text.chars().count() > MAX_TEXT || (html && !body.text.trim().is_empty()) {
            return Some("its notes on the server are longer than are kept here");
        }
    }
    if people {
        for name in ["RequiredAttendees", "OptionalAttendees"] {
            let Some(list) = node.child_in(TYPES, name) else { continue };
            if list.children.len() > MAX_PEOPLE {
                return Some("it has more people invited than are kept here");
            }
            let unwritable = |holder: &Node| {
                let mailbox = if holder.is(TYPES, "Mailbox") { Some(holder) } else { holder.child_in(TYPES, "Mailbox") };
                mailbox.and_then(mailbox_of).is_none_or(|address| routing(&address).is_none())
            };
            if list.children.iter().any(unwritable) {
                return Some("somebody invited has no address that can be written back from here");
            }
        }
    }
    None
}

/// The importance an item says.
fn importance(node: &Node) -> Importance {
    match child_text(node, "Importance") {
        "Low" => Importance::Low,
        "High" => Importance::High,
        _ => Importance::Normal,
    }
}

/// The id and change key of an item.
fn item_id(node: &Node) -> Option<(String, String)> {
    let id = node.child_in(TYPES, "ItemId")?;
    let value = id.attribute("Id").filter(|id| crate::folder::valid_id(id))?.to_owned();
    let key = id.attribute("ChangeKey").filter(|key| crate::folder::valid_id(key)).unwrap_or_default().to_owned();
    Some((value, key))
}

/// A calendar item as a server has it.
fn read_calendar(node: &Node) -> Option<RemoteEvent> {
    if !node.is(TYPES, "CalendarItem") {
        return None;
    }
    let (id, change_key) = item_id(node)?;
    let all_day = child_true(node, "IsAllDayEvent");
    let start_text = node.child_in(TYPES, "Start").map(|n| n.text.trim()).unwrap_or("");
    let end_text = node.child_in(TYPES, "End").map(|n| n.text.trim()).unwrap_or("");
    let start_zone = node
        .child_in(TYPES, "StartTimeZone")
        .and_then(|zone| zone.attribute("Id"))
        .or_else(|| node.child_in(TYPES, "StartTimeZoneId").map(|n| n.text.trim()))
        .unwrap_or("")
        .to_owned();
    let end_zone = node
        .child_in(TYPES, "EndTimeZone")
        .and_then(|zone| zone.attribute("Id"))
        .or_else(|| node.child_in(TYPES, "EndTimeZoneId").map(|n| n.text.trim()))
        .unwrap_or("")
        .to_owned();
    let (start, end) = if all_day {
        // The instants as the server gives them: an all-day event at midnight in its own zone is
        // often the evening before in UTC (`2026-11-22T23:00Z` for the 23rd), and which day it is
        // is read in its own zone (or here) by the mailbox (`whole_day`), never by UTC's date.
        let start = mailcraft_time::iso_to_timestamp(start_text, 0)?;
        let end = mailcraft_time::iso_to_timestamp(end_text, 0).unwrap_or(start);
        (start, end.max(start))
    } else {
        let start = mailcraft_time::iso_to_timestamp(start_text, 0)?;
        let end = mailcraft_time::iso_to_timestamp(end_text, 0).unwrap_or(start);
        (start, end.max(start))
    };
    let kind = match child_text(node, "CalendarItemType") {
        "Occurrence" => RemoteEventKind::Occurrence,
        "Exception" => RemoteEventKind::Exception,
        "RecurringMaster" => RemoteEventKind::SeriesMaster,
        _ => RemoteEventKind::Single,
    };
    let response = match child_text(node, "MyResponseType") {
        "Accept" | "Accepted" => Response::Accepted,
        "Tentative" => Response::Tentative,
        "Decline" | "Declined" => Response::Declined,
        _ => Response::None,
    };
    let show_as = match child_text(node, "LegacyFreeBusyStatus") {
        "Free" => ShowAs::Free,
        "Tentative" => ShowAs::Tentative,
        "OOF" => ShowAs::OutOfOffice,
        "WorkingElsewhere" => ShowAs::WorkingElsewhere,
        _ => ShowAs::Busy,
    };
    let reminder_minutes = if child_true(node, "ReminderIsSet") {
        child_number::<u32>(node, "ReminderMinutesBeforeStart").map(|minutes| minutes.min(40_320))
    } else {
        None
    };
    let recurrence = child_in_types(node, "Recurrence").and_then(read_recurrence);
    let mut event = RemoteEvent {
        id,
        change_key,
        uid: line(child_text(node, "UID"), 1_024),
        title: line(child_text(node, "Subject"), MAX_LINE),
        location: line(child_text(node, "Location"), MAX_LINE),
        description: body_text(node),
        start,
        end,
        all_day,
        start_zone: line(&start_zone, 64),
        end_zone: line(&end_zone, 64),
        organizer: organizer(node),
        attendees: attendees(node, "RequiredAttendees", false).into_iter().chain(attendees(node, "OptionalAttendees", true)).collect(),
        response,
        show_as,
        private: child_text(node, "Sensitivity") == "Private",
        cancelled: child_true(node, "IsCancelled"),
        kind,
        reminder_minutes,
        modified: child_time(node, "LastModifiedTime").unwrap_or(0),
        is_organizer: Some(child_text(node, "MyResponseType") == "Organizer"),
        recurrence,
        // (A timed series' first day is the day its rule starts on, in its own zone, as the
        // server says it: its start's day in UTC can be the day before or after.)
        series_day: if all_day { all_day_day(start_text, &start_zone) } else { rule_start(node).or_else(|| child_day(node, "Start")) },
        original: child_time(node, "OriginalStart"),
        categories: categories(node),
        importance: importance(node),
        options: ResponseOptions {
            request_responses: node.child_in(TYPES, "IsResponseRequested").is_none_or(|n| n.text.trim() != "false"),
            // (Not said: the schema's default, which lets them.)
            allow_proposals: node.child_in(TYPES, "AllowNewTimeProposal").is_none_or(|n| n.text.trim() != "false"),
        },
        attachments: child_true(node, "HasAttachments"),
        token: read_token(node),
        ..RemoteEvent::default()
    };
    if event.kind == RemoteEventKind::SeriesMaster {
        event.series_day = event.series_day.or_else(|| day_of(start_text));
    } else {
        event.series_day = None;
    }
    Some(event)
}

/// The day a `Recurrence`'s range says the rule starts on (`StartDate`, a day in the series' own
/// zone).
fn rule_start(node: &Node) -> Option<Date> {
    child_in_types(node, "Recurrence")?.children.get(1).and_then(|range| child_day(range, "StartDate"))
}

/// A child element in the types' namespace.
fn child_in_types<'n>(node: &'n Node, name: &str) -> Option<&'n Node> {
    node.child_in(TYPES, name)
}

/// The rule a `Recurrence` element says, when the mailbox can keep it.
fn read_recurrence(node: &Node) -> Option<Recurrence> {
    let pattern = node.children.first()?;
    let range = node.children.get(1);
    let interval = |p: &Node| p.child_in(TYPES, "Interval").and_then(|n| n.text.trim().parse::<u32>().ok()).unwrap_or(1).clamp(1, 999);
    let mut rule = Recurrence { interval: interval(pattern), ..Recurrence::default() };
    let mut named = false;
    match pattern.name.as_str() {
        "DailyRecurrence" => {
            rule.freq = Freq::Daily;
            named = true;
        }
        "WeeklyRecurrence" => {
            rule.freq = Freq::Weekly;
            // (The days it falls on: a series on Mondays and Wednesdays is not one on Mondays.)
            rule.by_day = days_of_week(child_text(pattern, "DaysOfWeek"));
            named = true;
        }
        "AbsoluteMonthlyRecurrence" => {
            rule.freq = Freq::Monthly;
            named = true;
        }
        "AbsoluteYearlyRecurrence" => {
            rule.freq = Freq::Yearly;
            named = true;
        }
        "RelativeMonthlyRecurrence" | "RelativeYearlyRecurrence" => {
            rule.freq = if pattern.name == "RelativeYearlyRecurrence" { Freq::Yearly } else { Freq::Monthly };
            rule.by_day = days_of_week(child_text(pattern, "DaysOfWeek"));
            rule.nth = Some(match child_text(pattern, "DayOfWeekIndex") {
                "First" => 1,
                "Second" => 2,
                "Third" => 3,
                "Fourth" => 4,
                "Last" => -1,
                _ => return None,
            });
            named = true;
        }
        _ => {}
    }
    if !named {
        return None;
    }
    if let Some(range) = range {
        match range.name.as_str() {
            "EndDateRecurrence" => rule.until = child_day(range, "EndDate"),
            "NumberedRecurrence" => {
                rule.count = range.child_in(TYPES, "NumberOfOccurrences").and_then(|n| n.text.trim().parse::<u32>().ok()).filter(|n| *n > 0)
            }
            _ => {}
        }
    }
    Some(rule)
}

/// The weekdays a `DaysOfWeek` text names (`Monday Wednesday`, or `Monday,Wednesday`).
fn days_of_week(text: &str) -> Vec<Weekday> {
    text.split([' ', ',', ';'])
        .filter_map(|day| match day.trim() {
            "Sunday" => Some(Weekday::Sun),
            "Monday" => Some(Weekday::Mon),
            "Tuesday" => Some(Weekday::Tue),
            "Wednesday" => Some(Weekday::Wed),
            "Thursday" => Some(Weekday::Thu),
            "Friday" => Some(Weekday::Fri),
            "Saturday" => Some(Weekday::Sat),
            _ => None,
        })
        .collect()
}

/// The property set of the mark a new event is made with ([`RemoteEvent::token`]): a name of
/// MailCraft's own, so that an event whose making was not answered is found again rather than
/// made twice ([`FindItems::marked`]).
const TOKEN_SET: &str = "6f1c3d2e-8a4b-4c5d-9e7f-1a2b3c4d5e6f";
const TOKEN_NAME: &str = "UltraGPWareToken";

/// A contact as a server has it.
fn read_contact(node: &Node) -> Option<RemoteContact> {
    if !node.is(TYPES, "Contact") {
        return None;
    }
    let (id, change_key) = item_id(node)?;
    let labeled = |name: &str, key: &str, map: &dyn Fn(&str) -> String| -> Vec<Labeled> {
        let Some(dict) = node.child_in(TYPES, name) else { return Vec::new() };
        dict.children
            .iter()
            .take(MAX_ENTRIES)
            .filter_map(|entry| {
                let value = line(entry.text.trim(), MAX_LINE);
                if value.is_empty() {
                    return None;
                }
                let key = entry.attribute(key).unwrap_or("");
                Some(Labeled { label: map(key), value })
            })
            .collect()
    };
    let email_label = |key: &str| {
        match key {
            "EmailAddress1" => "work",
            "EmailAddress2" => "home",
            "EmailAddress3" => "other",
            _ => "other",
        }
        .to_string()
    };
    let phone_label = |key: &str| {
        match key {
            "BusinessPhone" | "BusinessPhone2" => "business",
            "HomePhone" | "HomePhone2" => "home",
            "MobilePhone" => "mobile",
            "BusinessFax" => "business fax",
            "HomeFax" => "home fax",
            "OtherFax" => "other fax",
            "Pager" => "pager",
            "AssistantPhone" => "assistant",
            "CompanyMainPhone" => "company",
            _ => "other",
        }
        .to_string()
    };
    let addresses = node
        .child_in(TYPES, "PhysicalAddresses")
        .map(|dict| {
            dict.children
                .iter()
                .take(MAX_ENTRIES)
                .map(|entry| PostalAddress {
                    label: match entry.attribute("Key").unwrap_or("") {
                        "Business" => "business",
                        "Home" => "home",
                        _ => "other",
                    }
                    .to_string(),
                    street: text(child_text(entry, "Street"), MAX_LINE),
                    city: line(child_text(entry, "City"), MAX_LINE),
                    region: line(child_text(entry, "State"), MAX_LINE),
                    postal_code: line(child_text(entry, "PostalCode"), MAX_LINE),
                    country: line(child_text(entry, "CountryOrRegion"), MAX_LINE),
                })
                .filter(|address| !address.is_empty())
                .collect()
        })
        .unwrap_or_default();
    let websites: Vec<String> =
        node.child_in(TYPES, "BusinessHomePage").map(|n| line(&n.text, MAX_LINE)).filter(|site| !site.is_empty()).into_iter().collect();
    Some(RemoteContact {
        id,
        change_key,
        uid: String::new(),
        display_name: line(child_text(node, "DisplayName"), MAX_LINE),
        first: line(child_text(node, "GivenName"), MAX_LINE),
        middle: line(child_text(node, "MiddleName"), MAX_LINE),
        last: line(child_text(node, "Surname"), MAX_LINE),
        nickname: line(child_text(node, "Nickname"), MAX_LINE),
        company: line(child_text(node, "CompanyName"), MAX_LINE),
        title: line(child_text(node, "JobTitle"), MAX_LINE),
        department: line(child_text(node, "Department"), MAX_LINE),
        emails: labeled("EmailAddresses", "Key", &email_label),
        phones: labeled("PhoneNumbers", "Key", &phone_label),
        addresses,
        websites,
        birthday: child_day(node, "Birthday"),
        notes: body_text(node),
        modified: child_time(node, "LastModifiedTime").unwrap_or(0),
        ..RemoteContact::default()
    })
}

/// A to-do as a server has it.
fn read_task(node: &Node) -> Option<RemoteTask> {
    if !node.is(TYPES, "Task") {
        return None;
    }
    let (id, change_key) = item_id(node)?;
    let completed =
        if child_true(node, "IsComplete") || child_text(node, "Status") == "Completed" { child_time(node, "CompleteDate").or(Some(1)) } else { None };
    let reminder = child_true(node, "ReminderIsSet").then(|| child_time(node, "ReminderDueBy")).flatten();
    Some(RemoteTask {
        id,
        list: String::new(),
        change_key,
        title: line(child_text(node, "Subject"), MAX_LINE),
        notes: body_text(node),
        start: child_day(node, "StartDate"),
        due: child_day(node, "DueDate"),
        completed,
        importance: importance(node),
        categories: categories(node),
        reminder,
    })
}

/// The to-do lists a folder listing names.
pub fn task_lists(folders: &[FolderInfo]) -> Vec<RemoteTaskList> {
    folders
        .iter()
        .take(mailcraft_model::remote_tasks::MAX_TASK_LISTS)
        .map(|folder| RemoteTaskList { id: folder.id.as_str().to_owned(), complete: true, shared: false })
        .collect()
}

/// The folders of `kind` in a `FindFolder` page.
pub fn folders_of_kind(page: &crate::folder::FoldersPage, kind: Kind) -> Vec<FolderInfo> {
    page.folders.iter().filter(|folder| folder.class.eq_ignore_ascii_case(kind.class())).cloned().collect()
}

/// The `ExtendedFieldURI` of the mark.
fn token_uri() -> Element {
    Element::new("t:ExtendedFieldURI").attr("PropertySetId", TOKEN_SET).attr("PropertyName", TOKEN_NAME).attr("PropertyType", "String")
}

/// The mark an item carries, when it is one of ours.
fn read_token(node: &Node) -> String {
    node.children
        .iter()
        .filter(|child| child.is(TYPES, "ExtendedProperty"))
        .take(64)
        .find(|property| {
            property.child_in(TYPES, "ExtendedFieldURI").is_some_and(|uri| {
                uri.attribute("PropertyName") == Some(TOKEN_NAME)
                    && uri.attribute("PropertySetId").is_some_and(|set| set.eq_ignore_ascii_case(TOKEN_SET))
            })
        })
        .map(|property| child_text(property, "Value"))
        .filter(|value| !value.is_empty() && value.len() <= 64 && value.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-'))
        .unwrap_or("")
        .to_owned()
}

/// The `t:CalendarItem` element of a new event, whole. Its parts are in the schema's order (the
/// item's own, then the calendar's): a server that validates the order (Exchange Server) refuses
/// anything else.
pub fn calendar_item(event: &RemoteEvent, zone: &str, sender: Option<&Address>) -> Element {
    let mut item = Element::new("t:CalendarItem").child(Element::new("t:Subject").text(&line(&event.title, MAX_LINE)));
    if event.private {
        item = item.child(Element::new("t:Sensitivity").text("Private"));
    }
    item = item.child(Element::new("t:Body").attr("BodyType", "Text").text(&text(&event.description, MAX_TEXT)));
    if !event.categories.is_empty() {
        item = item.child(categories_element(&event.categories));
    }
    item = item.child(Element::new("t:Importance").text(importance_name(event.importance)));
    if let Some(minutes) = event.reminder_minutes {
        item = item
            .child(Element::new("t:ReminderIsSet").text("true"))
            .child(Element::new("t:ReminderMinutesBeforeStart").text(&minutes.min(MAX_REMINDER).to_string()));
    }
    // The extended properties belong to the item's own part, before the calendar's.
    if let Some(sender) = sender {
        for property in sender_properties(sender) {
            item = item.child(property);
        }
    }
    // An appointment with nobody invited is not a meeting, and says so: a server does not set
    // the flag by itself for one made over EWS, and older Grommunio versions throw when they
    // read it back (see `appointment_state_flags`).
    if !event.attendees.iter().any(|attendee| routing(&attendee.address).is_some()) {
        item = item.child(appointment_state_flags());
    }
    if !event.token.is_empty() {
        item = item.child(Element::new("t:ExtendedProperty").child(token_uri()).child(Element::new("t:Value").text(&event.token)));
    }
    item = item
        .child(Element::new("t:Start").text(&mailcraft_time::format_iso_utc(event.start)))
        .child(Element::new("t:End").text(&mailcraft_time::format_iso_utc(event.end.max(event.start))))
        .child(Element::new("t:IsAllDayEvent").text(if event.all_day { "true" } else { "false" }))
        .child(Element::new("t:LegacyFreeBusyStatus").text(show_as_name(event.show_as)))
        .child(Element::new("t:Location").text(&line(&event.location, MAX_LINE)))
        .child(Element::new("t:IsResponseRequested").text(if event.options.request_responses { "true" } else { "false" }));
    for (name, people) in attendee_lists(&event.attendees) {
        item = item.child(people.into_iter().fold(Element::new(name), Element::child));
    }
    if let Some(rule) = &event.recurrence {
        item = item.child(recurrence_element(rule, anchor_day(event.series_day, event.start, event.all_day, zone)));
    }
    if !zone.trim().is_empty() {
        item = item.child(Element::new("t:StartTimeZone").attr("Id", zone.trim())).child(Element::new("t:EndTimeZone").attr("Id", zone.trim()));
    }
    item.child(Element::new("t:AllowNewTimeProposal").text(if event.options.allow_proposals { "true" } else { "false" }))
}

/// The longest reminder written, in minutes (four weeks).
const MAX_REMINDER: u32 = 40_320;

fn importance_name(importance: Importance) -> &'static str {
    match importance {
        Importance::Low => "Low",
        Importance::Normal => "Normal",
        Importance::High => "High",
    }
}

fn show_as_name(show_as: ShowAs) -> &'static str {
    match show_as {
        ShowAs::Free => "Free",
        ShowAs::Tentative => "Tentative",
        ShowAs::OutOfOffice => "OOF",
        ShowAs::WorkingElsewhere => "WorkingElsewhere",
        ShowAs::Busy => "Busy",
    }
}

fn categories_element(categories: &[String]) -> Element {
    categories
        .iter()
        .take(MAX_CATEGORIES)
        .fold(Element::new("t:Categories"), |list, name| list.child(Element::new("t:String").text(&line(name, MAX_CATEGORY))))
}

/// The people invited, as the two lists a server keeps (required, then optional), each only when
/// it has somebody the server can name.
fn attendee_lists(people: &[Attendee]) -> Vec<(&'static str, Vec<Element>)> {
    [("t:RequiredAttendees", false), ("t:OptionalAttendees", true)]
        .into_iter()
        .map(|(name, optional)| {
            (name, people.iter().filter(|a| a.optional == optional).take(MAX_PEOPLE).filter_map(|a| attendee_element(&a.address)).collect())
        })
        .filter(|(_, list): &(&str, Vec<Element>)| !list.is_empty())
        .collect()
}

/// The day a series is anchored on: the first day it says it has, else the day its start falls
/// on (in `zone` for a whole-day one, whose midnight there may be the evening before in UTC).
fn anchor_day(series_day: Option<Date>, start: Timestamp, all_day: bool, zone: &str) -> Option<Date> {
    if series_day.is_some() {
        return series_day;
    }
    if all_day {
        return all_day_day(&mailcraft_time::format_iso_utc(start), zone);
    }
    match mailcraft_time::Zone::named(zone) {
        Some(zone) => Some(zone.wall(start).date),
        None => day_of(&mailcraft_time::format_iso_utc(start)),
    }
}

/// How a name goes to a server as one of the people invited: an address in SMTP form, or a
/// directory name (Exchange's `/o=…`), which goes as `EX`. Anything else — an empty field, a bare
/// name — is not sent: a server would answer that the people couldn't be resolved (Grommunio
/// says so in its window).
fn routing(address: &Address) -> Option<(&'static str, &str)> {
    let email = address.email.trim();
    if email.is_empty() {
        return None;
    }
    if Address::new("", email).is_valid() {
        return Some(("SMTP", email));
    }
    if email.starts_with('/') {
        return Some(("EX", email));
    }
    None
}

/// One of the people invited, when the server can name them.
fn attendee_element(address: &Address) -> Option<Element> {
    let (kind, email) = routing(address)?;
    let mut mailbox = Element::new("t:Mailbox");
    if !address.name.trim().is_empty() {
        mailbox = mailbox.child(Element::new("t:Name").text(&line(&address.name, 256)));
    }
    mailbox = mailbox.child(Element::new("t:EmailAddress").text(email)).child(Element::new("t:RoutingType").text(kind));
    Some(Element::new("t:Attendee").child(mailbox))
}

/// The `PR_SENT_REPRESENTING_*` properties, saying whose appointment it is: the account's own
/// address. A server that keeps an organizer for it (as Grommunio keeps none for a plain
/// appointment made over EWS, and then its window says the participants can't be resolved).
fn sender_properties(sender: &Address) -> Vec<Element> {
    sender_values(sender)
        .into_iter()
        .map(|(tag, value)| {
            Element::new("t:ExtendedProperty")
                .child(Element::new("t:ExtendedFieldURI").attr("PropertyTag", tag).attr("PropertyType", "String"))
                .child(Element::new("t:Value").text(value))
        })
        .collect()
}

/// The tags and values of the sender's properties ([`sender_properties`]).
fn sender_values(sender: &Address) -> [(&'static str, &str); 8] {
    let email = sender.email.trim();
    let name = if sender.name.trim().is_empty() { email } else { sender.name.trim() };
    // Who sent it and whom it represents: the same account. A server that keeps no organizer of
    // its own for a plain appointment over EWS (Grommunio) then has both, as one made in its
    // window has.
    [
        ("0x0042", name),
        ("0x0065", email),
        ("0x0064", "SMTP"),
        ("0x5D02", email),
        ("0x0C1A", name),
        ("0x0C1F", email),
        ("0x0C1E", "SMTP"),
        ("0x5D01", email),
    ]
}

/// `UpdateItem` setting only the sender's properties on the item the server just made: a server
/// that ignored them in the create (some Grommunio versions do) still takes them here.
pub fn sender_change(id: &str, change_key: &str, sender: &Address) -> Option<Element> {
    if change_key.trim().is_empty() {
        return None;
    }
    let mut updates = Element::new("t:Updates");
    for (tag, value) in sender_values(sender) {
        let property = Element::new("t:ExtendedProperty")
            .child(Element::new("t:ExtendedFieldURI").attr("PropertyTag", tag).attr("PropertyType", "String"))
            .child(Element::new("t:Value").text(value));
        updates = updates.child(
            Element::new("t:SetItemField")
                .child(Element::new("t:ExtendedFieldURI").attr("PropertyTag", tag).attr("PropertyType", "String"))
                .child(Element::new("t:CalendarItem").child(property)),
        );
    }
    let id = Element::new("t:ItemId").attr("Id", id).attr("ChangeKey", change_key.trim());
    Some(
        Element::new("m:UpdateItem")
            // (Only while the server still has the version the change was made on; without a key
            // — a creation, or the owner's own choice over the server's copy — whatever version
            // is there.)
            .attr("ConflictResolution", if change_key.trim().is_empty() { "AlwaysOverwrite" } else { "NeverOverwrite" })
            .attr("SendMeetingInvitationsOrCancellations", "SendToNone")
            .child(Element::new("m:ItemChanges").child(Element::new("t:ItemChange").child(id).child(updates))),
    )
}

/// `PidLidAppointmentStateFlags` (0x8217 in `PSETID_Appointment`), an appointment that is not a
/// meeting. A server keeps no such value for a plain appointment made over EWS, and Grommunio
/// before gromox commit 0029bc246 reads it with `getItemProp`, which fails with
/// `E-3127: failed to get item property` when it is absent — the item is then left out of
/// `FindItem` ("FindItem skipped an item"), and the event seems to have vanished.
fn appointment_state_flags() -> Element {
    Element::new("t:ExtendedProperty")
        .child(
            Element::new("t:ExtendedFieldURI")
                .attr("PropertySetId", "00062002-0000-0000-C000-000000000046")
                .attr("PropertyId", "33303")
                .attr("PropertyType", "Integer"),
        )
        .child(Element::new("t:Value").text("0"))
}

/// The `t:Recurrence` element of a rule, counted from `first`, the day of its first occurrence
/// (in the series' own zone). Its dates are days (`xs:date`), as the schema has them.
fn recurrence_element(rule: &Recurrence, first: Option<Date>) -> Element {
    let first = first.unwrap_or(Date { year: 1970, month: 1, day: 1 });
    let interval = rule.interval.clamp(1, 999).to_string();
    let days = || weekdays(rule, first);
    let nth = || nth_name(rule.nth.unwrap_or(1));
    let pattern = match rule.freq {
        Freq::Daily => Element::new("t:DailyRecurrence").child(Element::new("t:Interval").text(&interval)),
        Freq::Weekly => {
            Element::new("t:WeeklyRecurrence").child(Element::new("t:Interval").text(&interval)).child(Element::new("t:DaysOfWeek").text(&days()))
        }
        Freq::Monthly if rule.nth.is_some() => Element::new("t:RelativeMonthlyRecurrence")
            .child(Element::new("t:Interval").text(&interval))
            .child(Element::new("t:DaysOfWeek").text(&days()))
            .child(Element::new("t:DayOfWeekIndex").text(nth())),
        Freq::Yearly if rule.nth.is_some() => Element::new("t:RelativeYearlyRecurrence")
            .child(Element::new("t:DaysOfWeek").text(&days()))
            .child(Element::new("t:DayOfWeekIndex").text(nth()))
            .child(Element::new("t:Month").text(month_name(first.month))),
        Freq::Monthly => Element::new("t:AbsoluteMonthlyRecurrence")
            .child(Element::new("t:Interval").text(&interval))
            .child(Element::new("t:DayOfMonth").text(&first.day.to_string())),
        Freq::Yearly => Element::new("t:AbsoluteYearlyRecurrence")
            .child(Element::new("t:DayOfMonth").text(&first.day.to_string()))
            .child(Element::new("t:Month").text(month_name(first.month))),
    };
    let start = Element::new("t:StartDate").text(&first.iso());
    let range = if let Some(count) = rule.count {
        Element::new("t:NumberedRecurrence").child(start).child(Element::new("t:NumberOfOccurrences").text(&count.clamp(1, 999).to_string()))
    } else if let Some(until) = rule.until {
        Element::new("t:EndDateRecurrence").child(start).child(Element::new("t:EndDate").text(&until.iso()))
    } else {
        Element::new("t:NoEndRecurrence").child(start)
    };
    Element::new("t:Recurrence").child(pattern).child(range)
}

/// The weekdays of a rule, or the day of its first occurrence when it names none.
fn weekdays(rule: &Recurrence, first: Date) -> String {
    let days = if rule.by_day.is_empty() { vec![first.weekday()] } else { rule.by_day.clone() };
    days.iter()
        .take(7)
        .map(|day| match day {
            Weekday::Sun => "Sunday",
            Weekday::Mon => "Monday",
            Weekday::Tue => "Tuesday",
            Weekday::Wed => "Wednesday",
            Weekday::Thu => "Thursday",
            Weekday::Fri => "Friday",
            Weekday::Sat => "Saturday",
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn nth_name(nth: i8) -> &'static str {
    match nth {
        1 => "First",
        2 => "Second",
        3 => "Third",
        4 => "Fourth",
        -1 => "Last",
        _ => "First",
    }
}

fn month_name(month: u8) -> &'static str {
    match month {
        1 => "January",
        2 => "February",
        3 => "March",
        4 => "April",
        5 => "May",
        6 => "June",
        7 => "July",
        8 => "August",
        9 => "September",
        10 => "October",
        11 => "November",
        _ => "December",
    }
}

/// `CreateItem` with one calendar item in `folder` (empty: the default calendar of `mailbox`, the
/// account's own when that is empty).
pub fn create_item(folder: &str, mailbox: &str, item: Element, send: bool) -> Element {
    let operation = Element::new("m:CreateItem").attr("SendMeetingInvitations", if send { "SendToAllAndSaveCopy" } else { "SendToNone" });
    let folder = Element::new("m:SavedItemFolderId").child(folder_element(Kind::Calendar, folder, mailbox));
    operation.child(folder).child(Element::new("m:Items").child(item))
}

/// A folder by its id; empty: the default folder of its kind in `mailbox` (a shared mailbox's,
/// named by its address), or of the account's own when that is empty.
fn folder_element(kind: Kind, folder: &str, mailbox: &str) -> Element {
    if !folder.is_empty() {
        return Element::new("t:FolderId").attr("Id", folder);
    }
    let distinguished = Element::new("t:DistinguishedFolderId").attr("Id", kind.default_folder());
    match mailbox.trim() {
        "" => distinguished,
        address => distinguished.child(Element::new("t:Mailbox").child(Element::new("t:EmailAddress").text(address))),
    }
}

/// A `SetItemField` of the item's own type.
fn set_field(holder: &str, uri: &str, field: Element) -> Element {
    Element::new("t:SetItemField").child(Element::new("t:FieldURI").attr("FieldURI", uri)).child(Element::new(holder).child(field))
}

/// A `DeleteItemField`.
fn delete_field(uri: &str) -> Element {
    Element::new("t:DeleteItemField").child(Element::new("t:FieldURI").attr("FieldURI", uri))
}

/// `UpdateItem` of an event, with only the fields the upload says (`None` leaves a field as the
/// server has it), made to the version `change_key` names: a server that has a newer one refuses
/// it (`ErrorIrresolvableConflict`, `NeverOverwrite`) rather than lose what was changed there. `None` when there is
/// no such version to name: nothing is overwritten blind.
pub fn update_event(fields: &mailcraft_model::remote::EventFields, id: &str, change_key: &str, send: bool, zone: &str) -> Option<Element> {
    if change_key.trim().is_empty() {
        return None;
    }
    let mut updates = Element::new("t:Updates");
    let mut put = |field: Element| updates = std::mem::take(&mut updates).child(field);
    let set = |uri: &str, field: Element| set_field("t:CalendarItem", uri, field);
    if let Some(title) = &fields.title {
        put(set("item:Subject", Element::new("t:Subject").text(&line(title, MAX_LINE))));
    }
    if let Some(location) = &fields.location {
        put(set("calendar:Location", Element::new("t:Location").text(&line(location, MAX_LINE))));
    }
    if let Some(description) = &fields.description {
        put(set("item:Body", Element::new("t:Body").attr("BodyType", "Text").text(&text(description, MAX_TEXT))));
    }
    let zone = fields.zones.as_ref().map(|zones| zones.start.as_str()).filter(|zone| !zone.trim().is_empty()).unwrap_or(zone).trim();
    if let Some(time) = fields.time {
        put(set("calendar:Start", Element::new("t:Start").text(&mailcraft_time::format_iso_utc(time.start))));
        put(set("calendar:End", Element::new("t:End").text(&mailcraft_time::format_iso_utc(time.end.max(time.start)))));
        put(set("calendar:IsAllDayEvent", Element::new("t:IsAllDayEvent").text(if time.all_day { "true" } else { "false" })));
        if !zone.is_empty() {
            put(set("calendar:StartTimeZone", Element::new("t:StartTimeZone").attr("Id", zone)));
            put(set("calendar:EndTimeZone", Element::new("t:EndTimeZone").attr("Id", zone)));
        }
    }
    if let Some(show_as) = fields.show_as {
        put(set("calendar:LegacyFreeBusyStatus", Element::new("t:LegacyFreeBusyStatus").text(show_as_name(show_as))));
    }
    if let Some(private) = fields.private {
        put(set("item:Sensitivity", Element::new("t:Sensitivity").text(if private { "Private" } else { "Normal" })));
    }
    if let Some(reminder) = &fields.reminder {
        put(set("item:ReminderIsSet", Element::new("t:ReminderIsSet").text(if reminder.on { "true" } else { "false" })));
        if reminder.on {
            put(set(
                "item:ReminderMinutesBeforeStart",
                Element::new("t:ReminderMinutesBeforeStart").text(&reminder.minutes.min(MAX_REMINDER).to_string()),
            ));
        }
    }
    if let Some(repeat) = &fields.repeat {
        match &repeat.rule {
            // (Counted from the first day the series has here, whether its time changed or not.)
            Some(rule) => put(set("calendar:Recurrence", recurrence_element(rule, Some(repeat.first)))),
            None => put(delete_field("calendar:Recurrence")),
        }
    }
    if let Some(people) = &fields.attendees {
        let mut lists = attendee_lists(people);
        for (name, uri) in [("t:RequiredAttendees", "calendar:RequiredAttendees"), ("t:OptionalAttendees", "calendar:OptionalAttendees")] {
            let field = match lists.iter().position(|(list, _)| *list == name) {
                Some(at) => set(uri, lists.swap_remove(at).1.into_iter().fold(Element::new(name), Element::child)),
                None => delete_field(uri),
            };
            put(field);
        }
    }
    if let Some(categories) = &fields.categories {
        put(if categories.is_empty() { delete_field("item:Categories") } else { set("item:Categories", categories_element(categories)) });
    }
    if let Some(importance) = fields.importance {
        put(set("item:Importance", Element::new("t:Importance").text(importance_name(importance))));
    }
    if let Some(request) = fields.request_responses {
        put(set("calendar:IsResponseRequested", Element::new("t:IsResponseRequested").text(if request { "true" } else { "false" })));
    }
    if let Some(allow) = fields.allow_proposals {
        put(set("calendar:AllowNewTimeProposal", Element::new("t:AllowNewTimeProposal").text(if allow { "true" } else { "false" })));
    }
    let item_id = Element::new("t:ItemId").attr("Id", id).attr("ChangeKey", change_key.trim());
    Some(
        Element::new("m:UpdateItem")
            // (Only while the server still has the version the change was made on; without a key
            // — a creation, or the owner's own choice over the server's copy — whatever version
            // is there.)
            .attr("ConflictResolution", if change_key.trim().is_empty() { "AlwaysOverwrite" } else { "NeverOverwrite" })
            .attr("SendMeetingInvitationsOrCancellations", if send { "SendToAllAndSaveCopy" } else { "SendToNone" })
            .child(Element::new("m:ItemChanges").child(Element::new("t:ItemChange").child(item_id).child(updates))),
    )
}

/// `DeleteItem` of an item, as the version `change_key` names: to Deleted Items, or (a calendar
/// item) with a cancellation. `None` without a version to name: nothing is deleted blind.
pub fn delete_item(id: &str, change_key: &str, send: bool, soft: bool) -> Option<Element> {
    if change_key.trim().is_empty() {
        return None;
    }
    let delete_type = if soft { "SoftDelete" } else { "MoveToDeletedItems" };
    let operation = Element::new("m:DeleteItem")
        .attr("DeleteType", delete_type)
        .attr("SendMeetingCancellations", if send { "SendToAllAndSaveCopy" } else { "SendToNone" });
    let item_id = Element::new("t:ItemId").attr("Id", id).attr("ChangeKey", change_key.trim());
    Some(operation.child(Element::new("m:ItemIds").child(item_id)))
}

/// The id a `CreateItem`/`UpdateItem` answer gives the item.
pub fn saved(reply: &Reply, operation: &str) -> Result<(String, String), Error> {
    let messages = reply.messages(operation)?;
    let [message] = messages.as_slice() else { return Err(Error::Unexpected) };
    let node = message.ok()?;
    let items = node.child_in(MESSAGES, "Items").ok_or(Error::Unexpected)?;
    let item = items.children.iter().find(|c| *c.namespace == *TYPES).ok_or(Error::Unexpected)?;
    item_id(item).ok_or(Error::Unexpected)
}

/// What an `UpdateItem` answer says: that it was done, and the item's new version when the server
/// gives one ([`saved`] needs an item in it, which an update the server gave nothing back for has
/// not). A conflict or a refusal is the error it names.
pub fn updated(reply: &Reply) -> Result<(String, String), Error> {
    let messages = reply.messages("UpdateItem")?;
    let [message] = messages.as_slice() else { return Err(Error::Unexpected) };
    let node = message.ok()?;
    let Some(items) = node.child_in(MESSAGES, "Items") else { return Ok((String::new(), String::new())) };
    match items.children.iter().find(|c| *c.namespace == *TYPES) {
        Some(item) => item_id(item).ok_or(Error::Unexpected),
        None => Ok((String::new(), String::new())),
    }
}

/// Check the single response to a write that need not return an item.
pub fn acknowledged(reply: &Reply, operation: &str) -> Result<(), Error> {
    let messages = reply.messages(operation)?;
    let [message] = messages.as_slice() else { return Err(Error::Unexpected) };
    message.ok().map(|_| ())
}

/// Whether a `DeleteItem` answer says it was done.
pub fn deleted(reply: &Reply) -> Result<(), Error> {
    acknowledged(reply, "DeleteItem")
}

// ---- what goes up ----

/// What is sent as one item.
#[derive(Clone, PartialEq, Eq)]
pub enum ItemUp {
    /// A calendar item.
    Event(Box<RemoteEvent>),
    /// A contact.
    Contact(Box<RemoteContact>),
    /// A to-do.
    Task(Box<RemoteTask>),
}

impl std::fmt::Debug for ItemUp {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Event(_) => "ItemUp::Event(..)",
            Self::Contact(_) => "ItemUp::Contact(..)",
            Self::Task(_) => "ItemUp::Task(..)",
        })
    }
}

/// The `t:Contact` element of a contact: the whole of it, for a new one or a change.
pub fn contact_item(contact: &RemoteContact) -> Element {
    let mut item = Element::new("t:Contact")
        .child(Element::new("t:DisplayName").text(&line(&contact.display_name, MAX_LINE)))
        .child(Element::new("t:GivenName").text(&line(&contact.first, MAX_LINE)))
        .child(Element::new("t:MiddleName").text(&line(&contact.middle, MAX_LINE)))
        .child(Element::new("t:Surname").text(&line(&contact.last, MAX_LINE)))
        .child(Element::new("t:Nickname").text(&line(&contact.nickname, MAX_LINE)))
        .child(Element::new("t:CompanyName").text(&line(&contact.company, MAX_LINE)))
        .child(Element::new("t:JobTitle").text(&line(&contact.title, MAX_LINE)))
        .child(Element::new("t:Department").text(&line(&contact.department, MAX_LINE)));
    if !contact.notes.trim().is_empty() {
        item = item.child(Element::new("t:Body").attr("BodyType", "Text").text(&text(&contact.notes, MAX_TEXT)));
    }
    if !contact.emails.is_empty() {
        item = item.child(contact.emails.iter().take(3).enumerate().fold(Element::new("t:EmailAddresses"), |list, (n, entry)| {
            let key = match n {
                0 => "EmailAddress1",
                1 => "EmailAddress2",
                _ => "EmailAddress3",
            };
            list.child(Element::new("t:Entry").attr("Key", key).text(&line(&entry.value, MAX_LINE)))
        }));
    }
    if !contact.phones.is_empty() {
        item = item.child(contact.phones.iter().take(MAX_ENTRIES).fold(Element::new("t:PhoneNumbers"), |list, entry| {
            let key = match entry.label.to_ascii_lowercase().as_str() {
                "business" | "work" => "BusinessPhone",
                "home" => "HomePhone",
                "mobile" | "cell" => "MobilePhone",
                "business fax" => "BusinessFax",
                "home fax" => "HomeFax",
                "pager" => "Pager",
                "assistant" => "AssistantPhone",
                "company" => "CompanyMainPhone",
                _ => "OtherTelephone",
            };
            list.child(Element::new("t:Entry").attr("Key", key).text(&line(&entry.value, MAX_LINE)))
        }));
    }
    let with_addresses: Vec<_> = contact.addresses.iter().take(MAX_ENTRIES).collect();
    if !with_addresses.is_empty() {
        item = item.child(with_addresses.into_iter().fold(Element::new("t:PhysicalAddresses"), |list, address| {
            let key = match address.label.to_ascii_lowercase().as_str() {
                "business" | "work" => "Business",
                "home" => "Home",
                _ => "Other",
            };
            list.child(
                Element::new("t:Entry")
                    .attr("Key", key)
                    .child(Element::new("t:Street").text(&text(&address.street, MAX_LINE)))
                    .child(Element::new("t:City").text(&line(&address.city, MAX_LINE)))
                    .child(Element::new("t:State").text(&line(&address.region, MAX_LINE)))
                    .child(Element::new("t:PostalCode").text(&line(&address.postal_code, MAX_LINE)))
                    .child(Element::new("t:CountryOrRegion").text(&line(&address.country, MAX_LINE))),
            )
        }));
    }
    if let Some(site) = contact.websites.first().filter(|site| !site.trim().is_empty()) {
        item = item.child(Element::new("t:BusinessHomePage").text(&line(site, MAX_LINE)));
    }
    if let Some(day) = contact.birthday {
        item = item.child(Element::new("t:Birthday").text(&format!("{}T00:00:00Z", day.iso())));
    }
    item
}

/// The `t:Task` element of a to-do.
pub fn task_item(task: &RemoteTask) -> Element {
    let mut item = Element::new("t:Task")
        .child(Element::new("t:Subject").text(&line(&task.title, MAX_LINE)))
        .child(Element::new("t:Body").attr("BodyType", "Text").text(&text(&task.notes, MAX_TEXT)));
    if let Some(start) = task.start {
        item = item.child(Element::new("t:StartDate").text(&format!("{}T00:00:00Z", start.iso())));
    }
    if let Some(due) = task.due {
        item = item.child(Element::new("t:DueDate").text(&format!("{}T00:00:00Z", due.iso())));
    }
    match task.completed {
        Some(when) => {
            item = item
                .child(Element::new("t:Status").text("Completed"))
                .child(Element::new("t:PercentComplete").text("100"))
                .child(Element::new("t:IsComplete").text("true"))
                .child(Element::new("t:CompleteDate").text(&mailcraft_time::format_iso_utc(when)));
        }
        None => {
            item = item.child(Element::new("t:Status").text("NotStarted")).child(Element::new("t:PercentComplete").text("0"));
        }
    }
    let importance = match task.importance {
        Importance::Low => "Low",
        Importance::Normal => "Normal",
        Importance::High => "High",
    };
    item = item.child(Element::new("t:Importance").text(importance));
    if !task.categories.is_empty() {
        item = item.child(
            task.categories
                .iter()
                .take(MAX_CATEGORIES)
                .fold(Element::new("t:Categories"), |list, name| list.child(Element::new("t:String").text(&line(name, MAX_CATEGORY)))),
        );
    }
    if let Some(when) = task.reminder {
        item = item
            .child(Element::new("t:ReminderIsSet").text("true"))
            .child(Element::new("t:ReminderDueBy").text(&mailcraft_time::format_iso_utc(when)));
    }
    item
}

/// `CreateItem` with one item in `folder` (`None`: the server's default folder for its kind).
pub fn create_item_of_kind(kind: Kind, folder: Option<&str>, item: Element, send: bool) -> Element {
    let mut operation = Element::new("m:CreateItem");
    if kind == Kind::Calendar {
        operation = operation.attr("SendMeetingInvitations", if send { "SendToAllAndSaveCopy" } else { "SendToNone" });
    }
    let folder = folder.map_or_else(
        || Element::new("m:SavedItemFolderId").child(Element::new("t:DistinguishedFolderId").attr("Id", default_folder(kind))),
        |id| Element::new("m:SavedItemFolderId").child(Element::new("t:FolderId").attr("Id", id)),
    );
    operation.child(folder).child(Element::new("m:Items").child(item))
}

/// The field URI a child element of an item is set through.
fn field_uri(kind: Kind, name: &str) -> Option<&'static str> {
    let uri = match (kind, name) {
        (_, "Subject") => "item:Subject",
        (_, "Body") => "item:Body",
        (_, "Importance") => "item:Importance",
        (_, "Categories") => "item:Categories",
        (_, "ReminderIsSet") => "item:ReminderIsSet",
        (Kind::Calendar, "Start") => "calendar:Start",
        (Kind::Calendar, "End") => "calendar:End",
        (Kind::Calendar, "IsAllDayEvent") => "calendar:IsAllDayEvent",
        (Kind::Calendar, "Location") => "calendar:Location",
        (Kind::Calendar, "LegacyFreeBusyStatus") => "calendar:LegacyFreeBusyStatus",
        (Kind::Calendar, "Sensitivity") => "item:Sensitivity",
        (Kind::Calendar, "ReminderMinutesBeforeStart") => "item:ReminderMinutesBeforeStart",
        (Kind::Calendar, "IsResponseRequested") => "calendar:IsResponseRequested",
        (Kind::Calendar, "AllowNewTimeProposal") => "calendar:AllowNewTimeProposal",
        (Kind::Calendar, "RequiredAttendees") => "calendar:RequiredAttendees",
        (Kind::Calendar, "OptionalAttendees") => "calendar:OptionalAttendees",
        (Kind::Calendar, "StartTimeZone") => "calendar:StartTimeZone",
        (Kind::Calendar, "EndTimeZone") => "calendar:EndTimeZone",
        (Kind::Calendar, "Recurrence") => "calendar:Recurrence",
        (Kind::Contacts, "DisplayName") => "contacts:DisplayName",
        (Kind::Contacts, "GivenName") => "contacts:GivenName",
        (Kind::Contacts, "MiddleName") => "contacts:MiddleName",
        (Kind::Contacts, "Surname") => "contacts:Surname",
        (Kind::Contacts, "Nickname") => "contacts:Nickname",
        (Kind::Contacts, "CompanyName") => "contacts:CompanyName",
        (Kind::Contacts, "JobTitle") => "contacts:JobTitle",
        (Kind::Contacts, "Department") => "contacts:Department",
        (Kind::Contacts, "EmailAddresses") => "contacts:EmailAddresses",
        (Kind::Contacts, "PhoneNumbers") => "contacts:PhoneNumbers",
        (Kind::Contacts, "PhysicalAddresses") => "contacts:PhysicalAddresses",
        (Kind::Contacts, "BusinessHomePage") => "contacts:BusinessHomePage",
        (Kind::Contacts, "Birthday") => "contacts:Birthday",
        (Kind::Tasks, "StartDate") => "task:StartDate",
        (Kind::Tasks, "DueDate") => "task:DueDate",
        (Kind::Tasks, "Status") => "task:Status",
        (Kind::Tasks, "PercentComplete") => "task:PercentComplete",
        (Kind::Tasks, "IsComplete") => "task:IsComplete",
        (Kind::Tasks, "CompleteDate") => "task:CompleteDate",
        (Kind::Tasks, "ReminderDueBy") => "item:ReminderDueBy",
        _ => return None,
    };
    Some(uri)
}

/// The fields that are cleared when an item's whole state doesn't name them.
fn clearable(kind: Kind) -> &'static [&'static str] {
    match kind {
        Kind::Calendar => &[
            "Sensitivity",
            "ReminderIsSet",
            "ReminderMinutesBeforeStart",
            "RequiredAttendees",
            "OptionalAttendees",
            "Recurrence",
            "StartTimeZone",
            "EndTimeZone",
        ],
        Kind::Contacts => &["EmailAddresses", "PhoneNumbers", "PhysicalAddresses", "BusinessHomePage", "Birthday"],
        Kind::Tasks => &["StartDate", "DueDate", "CompleteDate", "Categories", "ReminderIsSet", "ReminderDueBy"],
    }
}

/// `UpdateItem` of an item, with the whole of what the item is now set.
pub fn update_item(kind: Kind, item: &ItemUp, id: &str, change_key: &str, send: bool, zone: &str) -> Element {
    let mut operation = Element::new("m:UpdateItem");
    if kind == Kind::Calendar {
        operation = operation.attr("SendMeetingInvitationsOrCancellations", if send { "SendToAllAndSaveCopy" } else { "SendToNone" });
    }
    let item_id = match change_key.trim().is_empty() {
        true => Element::new("t:ItemId").attr("Id", id),
        false => Element::new("t:ItemId").attr("Id", id).attr("ChangeKey", change_key),
    };
    let holder = match kind {
        Kind::Calendar => "t:CalendarItem",
        Kind::Contacts => "t:Contact",
        Kind::Tasks => "t:Task",
    };
    let full = match item {
        ItemUp::Event(event) => calendar_item(event, zone, None),
        ItemUp::Contact(contact) => contact_item(contact),
        ItemUp::Task(task) => task_item(task),
    };
    let mut updates = Element::new("t:Updates");
    let mut named: Vec<&str> = Vec::new();
    for part in full.parts() {
        let Some(uri) = field_uri(kind, part.name().trim_start_matches("t:")) else { continue };
        named.push(part.name().trim_start_matches("t:"));
        updates = updates.child(
            Element::new("t:SetItemField").child(Element::new("t:FieldURI").attr("FieldURI", uri)).child(Element::new(holder).child(part.clone())),
        );
    }
    for name in clearable(kind) {
        if named.contains(name) {
            continue;
        }
        if let Some(uri) = field_uri(kind, name) {
            updates = updates.child(Element::new("t:DeleteItemField").child(Element::new("t:FieldURI").attr("FieldURI", uri)));
        }
    }
    let change = Element::new("t:ItemChange").child(item_id).child(updates);
    // (Only while the server still has the version the change was made on; without a key — a
    // creation, or the owner's own choice over the server's copy — whatever version is there.)
    operation
        .attr("ConflictResolution", if change_key.trim().is_empty() { "AlwaysOverwrite" } else { "NeverOverwrite" })
        .child(Element::new("m:ItemChanges").child(change))
}

fn default_folder(kind: Kind) -> &'static str {
    match kind {
        Kind::Calendar => "calendar",
        Kind::Contacts => "contacts",
        Kind::Tasks => "tasks",
    }
}

/// `UpdateItem` of a to-do, with only what `patch` says (`None` leaves a field as the server has
/// it).
pub fn update_task(patch: &mailcraft_model::TaskPatch, id: &str, change_key: &str) -> Element {
    let mut updates = Element::new("t:Updates");
    let mut put = |field: Element| updates = std::mem::take(&mut updates).child(field);
    if let Some(title) = &patch.title {
        put(set_field("t:Task", "item:Subject", Element::new("t:Subject").text(&line(title, MAX_LINE))));
    }
    if let Some(notes) = &patch.notes {
        put(set_field("t:Task", "item:Body", Element::new("t:Body").attr("BodyType", "Text").text(&text(notes, MAX_TEXT))));
    }
    for (field, name, uri) in [(patch.start, "t:StartDate", "task:StartDate"), (patch.due, "t:DueDate", "task:DueDate")] {
        match field {
            Some(Some(day)) => put(set_field("t:Task", uri, Element::new(name).text(&format!("{}T00:00:00Z", day.iso())))),
            Some(None) => put(delete_field(uri)),
            None => {}
        }
    }
    if let Some(completed) = patch.completed {
        match completed {
            Some(when) => {
                put(set_field("t:Task", "task:Status", Element::new("t:Status").text("Completed")));
                put(set_field("t:Task", "task:PercentComplete", Element::new("t:PercentComplete").text("100")));
                put(set_field("t:Task", "task:IsComplete", Element::new("t:IsComplete").text("true")));
                put(set_field("t:Task", "task:CompleteDate", Element::new("t:CompleteDate").text(&mailcraft_time::format_iso_utc(when))));
            }
            None => {
                put(set_field("t:Task", "task:Status", Element::new("t:Status").text("NotStarted")));
                put(set_field("t:Task", "task:PercentComplete", Element::new("t:PercentComplete").text("0")));
                put(set_field("t:Task", "task:IsComplete", Element::new("t:IsComplete").text("false")));
                put(delete_field("task:CompleteDate"));
            }
        }
    }
    if let Some(importance) = patch.importance {
        let name = match importance {
            Importance::Low => "Low",
            Importance::Normal => "Normal",
            Importance::High => "High",
        };
        put(set_field("t:Task", "item:Importance", Element::new("t:Importance").text(name)));
    }
    if let Some(categories) = &patch.categories {
        if categories.is_empty() {
            put(delete_field("item:Categories"));
        } else {
            put(set_field(
                "t:Task",
                "item:Categories",
                categories
                    .iter()
                    .take(MAX_CATEGORIES)
                    .fold(Element::new("t:Categories"), |list, name| list.child(Element::new("t:String").text(&line(name, MAX_CATEGORY)))),
            ));
        }
    }
    if let Some(reminder) = patch.reminder {
        match reminder {
            Some(when) => {
                put(set_field("t:Task", "item:ReminderIsSet", Element::new("t:ReminderIsSet").text("true")));
                put(set_field("t:Task", "item:ReminderDueBy", Element::new("t:ReminderDueBy").text(&mailcraft_time::format_iso_utc(when))));
            }
            None => {
                put(delete_field("item:ReminderIsSet"));
                put(delete_field("item:ReminderDueBy"));
            }
        }
    }
    let item_id = match change_key.trim().is_empty() {
        true => Element::new("t:ItemId").attr("Id", id),
        false => Element::new("t:ItemId").attr("Id", id).attr("ChangeKey", change_key),
    };
    Element::new("m:UpdateItem")
        .attr("ConflictResolution", "AlwaysOverwrite")
        .child(Element::new("m:ItemChanges").child(Element::new("t:ItemChange").child(item_id).child(updates)))
}

/// `DeleteItem` of an item: to Deleted Items, or (a calendar item) with a cancellation.
pub fn delete_item_of_kind(kind: Kind, id: &str, change_key: &str, send: bool, soft: bool) -> Element {
    let delete_type = if soft { "SoftDelete" } else { "MoveToDeletedItems" };
    let mut operation = Element::new("m:DeleteItem").attr("DeleteType", delete_type);
    if kind == Kind::Calendar {
        operation = operation.attr("SendMeetingCancellations", if send { "SendToAllAndSaveCopy" } else { "SendToNone" });
    }
    let item_id = match change_key.trim().is_empty() {
        true => Element::new("t:ItemId").attr("Id", id),
        false => Element::new("t:ItemId").attr("Id", id).attr("ChangeKey", change_key),
    };
    operation.child(Element::new("m:ItemIds").child(item_id))
}

/// The response the owner makes to somebody else's invitation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Answer {
    /// Accept it.
    Accept,
    /// Accept it tentatively.
    Tentative,
    /// Decline it.
    Decline,
}

/// `CreateItem` with an `AcceptItem`/`TentativeItem`/`DeclineItem` for a meeting the owner was
/// invited to, as the version `change_key` names (a server that has a newer one refuses it). With
/// `send`, the server sends the answer, with `comment`, to the organizer; without, it only saves
/// it ([`answered`] gives what it saved, which is then deleted: nobody is written to).
pub fn meeting_answer(answer: Answer, id: &str, change_key: &str, comment: &str, send: bool) -> Element {
    let name = match answer {
        Answer::Accept => "AcceptItem",
        Answer::Tentative => "TentativeItem",
        Answer::Decline => "DeclineItem",
    };
    let reference = match change_key.trim() {
        "" => Element::new("t:ReferenceItemId").attr("Id", id),
        key => Element::new("t:ReferenceItemId").attr("Id", id).attr("ChangeKey", key),
    };
    let mut item = Element::new(&format!("t:{name}"));
    if send && !comment.trim().is_empty() {
        item = item.child(Element::new("t:Body").attr("BodyType", "Text").text(&text(comment, 2_000)));
    }
    item = item.child(reference);
    Element::new("m:CreateItem")
        .attr("MessageDisposition", if send { "SendAndSaveCopy" } else { "SaveOnly" })
        .child(Element::new("m:Items").child(item))
}

/// `GetItem` of an item's `UID`, the name its series and their occurrences share.
pub fn get_uid(id: &str) -> Element {
    Element::new("m:GetItem")
        .child(
            Element::new("m:ItemShape")
                .child(Element::new("t:BaseShape").text("IdOnly"))
                .child(Element::new("t:AdditionalProperties").child(Element::new("t:FieldURI").attr("FieldURI", "calendar:UID"))),
        )
        .child(Element::new("m:ItemIds").child(Element::new("t:ItemId").attr("Id", id)))
}

/// The `UID` a [`get_uid`] answer gives (empty when it gives none), and the item's version.
pub fn read_uid(reply: &Reply) -> Result<(String, String), Error> {
    let messages = reply.messages("GetItem")?;
    let [message] = messages.as_slice() else { return Err(Error::Unexpected) };
    let node = message.ok()?;
    let items = node.child_in(MESSAGES, "Items").ok_or(Error::Unexpected)?;
    let item = items.children.iter().find(|c| *c.namespace == *TYPES).ok_or(Error::Unexpected)?;
    let key = item_id(item).map(|(_, key)| key).unwrap_or_default();
    Ok((line(child_text(item, "UID"), 1_024), key))
}

/// `GetItem` of an item's notes and people, as plain text: whether they can be written back
/// ([`not_kept_whole`]).
pub fn get_kept(id: &str) -> Element {
    let fields = ["item:Body", "calendar:RequiredAttendees", "calendar:OptionalAttendees"]
        .iter()
        .fold(Element::new("t:AdditionalProperties"), |list, uri| list.child(Element::new("t:FieldURI").attr("FieldURI", uri)));
    Element::new("m:GetItem")
        .child(
            Element::new("m:ItemShape")
                .child(Element::new("t:BaseShape").text("IdOnly"))
                .child(Element::new("t:BodyType").text("Text"))
                .child(fields),
        )
        .child(Element::new("m:ItemIds").child(Element::new("t:ItemId").attr("Id", id)))
}

/// What a [`get_kept`] answer says: why the notes or the people can't be written back, if so.
pub fn read_kept(reply: &Reply, notes: bool, people: bool) -> Result<Option<&'static str>, Error> {
    let messages = reply.messages("GetItem")?;
    let [message] = messages.as_slice() else { return Err(Error::Unexpected) };
    let node = message.ok()?;
    let items = node.child_in(MESSAGES, "Items").ok_or(Error::Unexpected)?;
    let item = items.children.iter().find(|c| *c.namespace == *TYPES).ok_or(Error::Unexpected)?;
    Ok(not_kept_whole(item, notes, people))
}

/// What a server saved of an answer that was not sent (some answer with none).
pub fn answered(reply: &Reply) -> Result<Option<(String, String)>, Error> {
    let messages = reply.messages("CreateItem")?;
    let [message] = messages.as_slice() else { return Err(Error::Unexpected) };
    let node = message.ok()?;
    Ok(node.child_in(MESSAGES, "Items").and_then(|items| items.children.iter().find(|c| *c.namespace == *TYPES)).and_then(item_id))
}

#[cfg(test)]
#[path = "directory_tests.rs"]
mod tests;

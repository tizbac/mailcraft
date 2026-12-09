// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The search for an account's calendar and contacts servers, as the host drives it, against the
//! strict stand-in of `mailcraft-dav` (nothing here is a real account's).

use std::sync::Mutex;

use mailcraft_dav::href::Origin;
use mailcraft_dav::http::{HttpExchange, HttpRequest, HttpResponse, TransportError};
use mailcraft_dav::standin::StandIn;
use mailcraft_model::{DavFindFailure, DavFindQuestion};

use super::*;
use crate::dns_srv::SrvTarget;

const USER: &str = "owner@example.org";
const PASSWORD: &str = "test-only-not-a-secret";
const DAV: &str = "https://dav.example.net";

/// One request that reached the world: its origin, and whether it carried the password.
type Sent = (String, bool);

/// The stand-in at `origin`, and the domain's own name, whose well-known address sends the search
/// there.
struct World {
    server: StandIn,
    origin: String,
    log: Mutex<Vec<Sent>>,
}

impl World {
    fn new() -> World {
        let server = StandIn::new(DAV, USER, PASSWORD).unwrap();
        server.add_calendar("work", "Work", false);
        server.add_calendar("shared", "Shared", true);
        server.add_task_list("tasks", "Tasks");
        server.add_address_book("people", "People", false);
        World { server, origin: DAV.into(), log: Mutex::new(Vec::new()) }
    }

    /// A stand-in at `origin` with two calendars and a book, answering nothing else.
    fn at(origin: &str, user: &str) -> World {
        let server = StandIn::new(origin, user, PASSWORD).unwrap();
        server.add_calendar("work", "Work", false);
        server.add_address_book("people", "People", false);
        World { server, origin: origin.to_owned(), log: Mutex::new(Vec::new()) }
    }

    fn to(&self, origin: &str) -> Vec<Sent> {
        self.log.lock().unwrap().iter().filter(|(o, _)| o == origin).cloned().collect()
    }
}

impl HttpExchange for World {
    fn exchange(&self, request: &HttpRequest) -> Result<HttpResponse, TransportError> {
        let origin = Origin::parse(request.url()).unwrap().base();
        self.log.lock().unwrap().push((origin.clone(), request.field("authorization").is_some()));
        if request.url().starts_with("https://old.example.org/") {
            return Ok(HttpResponse::new(301, Vec::new()).with_field("Location", &format!("{DAV}/dav/")));
        }
        if request.url().starts_with("https://example.org/.well-known/") {
            return Ok(HttpResponse::new(301, Vec::new()).with_field("Location", &format!("{DAV}/dav/")));
        }
        if origin == self.origin { Ok(self.server.handle(request)) } else { Err(TransportError::Unreachable) }
    }
}

fn ask<'a>(calendars: &'a str, contacts: &'a str, password: &'a str) -> DavFindAsk<'a> {
    DavFindAsk { email: USER, mail_host: "", username: "", password, calendars, contacts, trusted: "", password_for: None }
}

fn no_srv(_: DavService, _: &str) -> Option<DavRecords> {
    None
}

#[test]
fn a_typed_address_is_the_only_place_asked_and_its_homes_and_counts_come_back() {
    let world = World::new();
    let typed = format!("{DAV}/dav/");
    let found = find_with(&ask(&typed, &typed, PASSWORD), &world, &mut no_srv, &mut |host, _| panic!("asked about {host}"), &|| false).unwrap();
    assert_eq!(found.calendar_homes, vec![format!("{DAV}/dav/cal/owner/")]);
    assert_eq!(found.contact_homes.len(), 1);
    assert_eq!((found.calendars, found.address_books), (2, 1));
    assert!(found.passed_over >= 1, "the task list is not read");
    let sent = world.log.lock().unwrap().clone();
    assert!(sent.iter().all(|(origin, _)| origin == DAV), "nowhere but the typed host");
    assert!(!sent[0].1, "the first request carries no password");
    assert!(world.server.violations().is_empty());
}

#[test]
fn a_linchange_search_consents_to_the_mail_host_and_no_other() {
    let mut asked = linchange_question("Mail.Example.org.");
    assert_eq!(asked("mail.example.org", DavFindQuestion::OwnDomain), Some(true));
    assert_eq!(asked("mail.example.org.", DavFindQuestion::Elsewhere), Some(true));
    assert_eq!(asked("example.org", DavFindQuestion::OwnDomain), Some(false));
    assert_eq!(asked("dav.example.net", DavFindQuestion::Elsewhere), Some(false));
    assert_eq!(asked("", DavFindQuestion::Elsewhere), Some(false));
}

#[test]
fn a_linchange_search_finds_the_homes_the_mail_host_names() {
    // The mail host is the server the stand-in keeps the calendars and the books on: the search
    // goes from it, and the homes it names come back.
    let world = World::new();
    let mut ask = ask("", "", PASSWORD);
    ask.mail_host = "dav.example.net";
    let found = find_with(&ask, &world, &mut no_srv, &mut linchange_question("dav.example.net"), &|| false).unwrap();
    assert_eq!(found.calendar_homes, vec![format!("{DAV}/dav/cal/owner/")]);
    assert_eq!(found.contact_homes.len(), 1);
    assert!(found.calendars >= 1 && found.address_books >= 1);
}

#[test]
fn the_address_a_linchange_search_is_driven_by_is_the_mail_host_s_own() {
    // The domain the search looks in is the machine that takes the mail, not the one written in
    // the address: a Linchange account at `example.org` whose mail is taken by
    // `mail.linchange.example.net` is searched at the latter.
    assert_eq!(on_mail_host("noor@example.org", "Mail.Linchange.Example.net."), "noor@mail.linchange.example.net");
    // Nothing the address holds can make the search ask for a host it wasn't given.
    assert_eq!(on_mail_host("  <not an address>  ", "mail.example.org"), "notanaddress@mail.example.org");
    assert_eq!(on_mail_host("@mail.example.org", "mail.example.org"), "user@mail.example.org");
    assert_eq!(on_mail_host("x", "mail.example.org"), "x@mail.example.org");
    assert_eq!(on_mail_host(&"a".repeat(200), "mail.example.org").split_once('@').map_or("", |(_, d)| d), "mail.example.org");
}

#[test]
fn a_linchange_search_never_asks_the_domain_written_in_the_address() {
    // The address says `example.org`, whose well-known address would redirect to the stand-in;
    // the mail is taken by another machine, and that is the only one the search goes to.
    const MX: &str = "https://mail.linchange.example.net";
    let world = World::at(MX, "noor@example.org");
    let on = on_mail_host("noor@example.org", "mail.linchange.example.net");
    let ask = DavFindAsk {
        email: &on,
        mail_host: "mail.linchange.example.net",
        username: "noor@example.org",
        password: PASSWORD,
        calendars: "",
        contacts: "",
        trusted: "",
        password_for: None,
    };
    let found = find_with(&ask, &world, &mut no_srv, &mut linchange_question("mail.linchange.example.net"), &|| false).unwrap();
    assert_eq!(found.calendar_homes, vec![format!("{MX}/dav/cal/owner/")]);
    assert_eq!(found.contact_homes.len(), 1);
    let sent = world.log.lock().unwrap().clone();
    assert!(!sent.is_empty() && sent.iter().all(|(origin, _)| origin == MX), "nothing went to the address's domain: {sent:?}");
}

#[test]
fn the_host_the_domain_sends_the_search_to_is_asked_about_and_a_no_sends_it_nothing() {
    for yes in [false, true] {
        let world = World::new();
        let mut asked = Vec::new();
        let found = find_with(
            &ask("", "", PASSWORD),
            &world,
            &mut no_srv,
            &mut |host, why| {
                asked.push((host.to_string(), why));
                // (Asked before anything went there.)
                assert!(world.to(DAV).is_empty());
                Some(yes)
            },
            &|| false,
        );
        assert_eq!(asked, vec![("dav.example.net".to_string(), DavFindQuestion::Elsewhere)], "one question for both kinds");
        if yes {
            let found = found.unwrap();
            assert_eq!((found.calendars, found.address_books), (2, 1));
            assert!(world.to("https://example.org").iter().all(|(_, password)| !password), "the domain's own name gets no password");
        } else {
            assert_eq!(found, Err(DavFindFailure::Declined));
            assert!(world.to(DAV).is_empty());
        }
    }
}

#[test]
fn an_owner_who_gave_up_ends_the_search_and_nothing_more_is_sent() {
    let world = World::new();
    let found = find_with(&ask("", "", PASSWORD), &world, &mut no_srv, &mut |_, _| None, &|| false);
    assert_eq!(found, Err(DavFindFailure::Declined));
    assert!(world.to(DAV).is_empty());
}

#[test]
fn a_refused_password_ends_the_search_at_once() {
    let world = World::new();
    let typed = format!("{DAV}/dav/");
    let found = find_with(&ask(&typed, "", "wrong"), &world, &mut no_srv, &mut |_, _| Some(true), &|| false);
    assert_eq!(found, Err(DavFindFailure::SignInRefused));
    assert_eq!(world.to(DAV).iter().filter(|(_, password)| *password).count(), 1, "tried once, not again");
}

#[test]
fn microsoft_and_google_addresses_end_the_search_and_nothing_is_sent() {
    for (email, failure) in [("ada@outlook.com", DavFindFailure::Microsoft), ("ada@gmail.com", DavFindFailure::Google)] {
        let world = World::new();
        let found = find_with(&DavFindAsk { email, ..ask("", "", PASSWORD) }, &world, &mut no_srv, &mut |_, _| Some(true), &|| false);
        assert_eq!(found, Err(failure));
        assert!(world.log.lock().unwrap().is_empty());
    }
}

#[test]
fn a_typed_address_that_is_not_https_is_refused_before_anything_is_sent() {
    let world = World::new();
    let found = find_with(&ask("http://dav.example.net/dav/", "", PASSWORD), &world, &mut no_srv, &mut |_, _| Some(true), &|| false);
    assert_eq!(found, Err(DavFindFailure::BadSettings));
    assert!(world.log.lock().unwrap().is_empty());
}

#[test]
fn the_look_up_is_asked_by_the_fixed_service_and_the_domain_only() {
    let world = World::new();
    let mut looked = Vec::new();
    let mut srv = |service: DavService, domain: &str| {
        looked.push((service, domain.to_string()));
        (service == DavService::CalDav)
            .then(|| DavRecords { targets: vec![SrvTarget { host: "dav.example.net".into(), port: 443 }], path: Some("/dav/".into()) })
    };
    // (A host the domain's own SRV record names is the domain's word: the owner isn't asked.)
    let found =
        find_with(&ask("", "", PASSWORD), &world, &mut srv, &mut |host, _| panic!("asked about {host}, which the SRV record named"), &|| false)
            .unwrap();
    assert!(looked.contains(&(DavService::CalDav, "example.org".to_string())));
    assert!(looked.contains(&(DavService::CardDav, "example.org".to_string())));
    assert_eq!(found.calendars, 2);
}

#[test]
fn a_search_that_was_stopped_sends_nothing_more() {
    let world = World::new();
    let typed = format!("{DAV}/dav/");
    // Stopped once the first request went out: no second, and so no password.
    let found = find_with(&ask(&typed, &typed, PASSWORD), &world, &mut no_srv, &mut |_, _| Some(true), &|| !world.log.lock().unwrap().is_empty());
    assert_eq!(found, Err(DavFindFailure::Declined));
    let sent = world.log.lock().unwrap().clone();
    assert_eq!(sent.len(), 1);
    assert!(!sent[0].1);
}

/// A server's own password, held for the origin it was given for, goes unasked there alone: a
/// redirect to the mail server (which the mail password may reach unasked) asks first, and a no
/// sends it nothing (#1971 review).
#[test]
fn a_servers_own_password_goes_unasked_only_to_its_origin() {
    let typed = "https://old.example.org/dav/";
    // The mail password: the mail server has it unasked.
    let world = World::new();
    let mail = DavFindAsk { mail_host: "dav.example.net", ..ask(typed, "", PASSWORD) };
    let found = find_with(&mail, &world, &mut no_srv, &mut |host, _| panic!("asked about {host}"), &|| false);
    assert!(found.is_ok());
    assert!(world.to(DAV).iter().any(|(_, password)| *password));
    // Held for the typed origin: the mail server is asked about, and a no sends it nothing.
    let world = World::new();
    let own = DavFindAsk { password_for: Some("https://old.example.org"), ..mail };
    let mut asked = Vec::new();
    let found = find_with(
        &own,
        &world,
        &mut no_srv,
        &mut |host, _| {
            asked.push(host.to_string());
            Some(false)
        },
        &|| false,
    );
    assert_eq!(asked, ["dav.example.net"]);
    assert!(found.is_err());
    assert!(world.to(DAV).iter().all(|(_, password)| !password), "nothing with the password went there");
    // A yes lets it go.
    let world = World::new();
    let found = find_with(&own, &world, &mut no_srv, &mut |_, _| Some(true), &|| false);
    assert!(found.is_ok());
}

/// A server's own password given for no address is for no host unasked, the mail server's
/// included (#1971 review).
#[test]
fn a_servers_own_password_for_no_address_is_asked_about_everywhere() {
    let world = World::new();
    let own = DavFindAsk { mail_host: "dav.example.net", password_for: Some(""), ..ask("", "", PASSWORD) };
    let mut asked = Vec::new();
    let found = find_with(
        &own,
        &world,
        &mut no_srv,
        &mut |host, _| {
            asked.push(host.to_string());
            Some(false)
        },
        &|| false,
    );
    assert!(found.is_err());
    assert!(asked.contains(&"dav.example.net".to_string()));
    assert!(world.log.lock().unwrap().iter().all(|(_, password)| !password), "no password went anywhere");
}

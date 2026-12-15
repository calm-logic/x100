mod common;

use common::helper::{FakeHelper, WINDOW};
use common::open::{Open, settled};
use common::*;
use gpui::{Entity, Modifiers, point, px, size};
use x100_app::session::Session;
use x100_app::tabs::saved::TabsFolder;
use x100_app::tabs::{self, Item, Tab, TabId};
use x100_app::web::{self, BrowserTab, PageView};
use x100_core::environment::{Environment, EnvironmentKind, EnvironmentPurpose, EnvironmentStatus};
use x100_core::event::ProjectEvent;
use x100_core::id::{EnvironmentId, MessageId};
use x100_core::message::{Message, Route};
use x100_core::party::Actor;
use x100_preview::Command;

const SITE: &str = "http://127.0.0.1:9";

fn with_helper() -> (Open, FakeHelper) {
    let mut o = settled();
    let helper = FakeHelper::new(o.run.daemon.dir.path());
    let global = helper.global();
    o.vcx.update(|_, cx| cx.set_global(global));
    (o, helper)
}

fn at(path: &str) -> String {
    format!("{SITE}/{path}")
}

fn load(path: &str) -> Command {
    Command::Load { url: at(path) }
}

fn item(path: &str) -> Item {
    Item::Page(at(path))
}

fn open_page(o: &mut Open, path: &str) {
    o.follow(tabs::Open::Page(at(path)));
    pump(&mut o.vcx);
}

fn page(o: &Open) -> Entity<PageView> {
    let tab = o.view::<BrowserTab>();
    o.vcx.read(|cx| tab.read(cx).page().clone())
}

fn shown(o: &Open) -> TabId {
    let main = o.main();
    o.vcx
        .read(|cx| main.read(cx).strip().shown())
        .expect("a shown tab")
}

fn title(o: &Open, id: TabId) -> String {
    let main = o.main();
    o.vcx
        .read(|cx| main.read(cx).title(id).expect("a title").text.clone())
}

fn session(o: &Open) -> Entity<Session> {
    o.vcx
        .read(|cx| o.window.read(cx).unwrap().session().clone())
}

fn place(o: &mut Open) -> Command {
    let b = bounds(&mut o.vcx, "page").expect("the page area is drawn");
    let scale = o.vcx.update(|window, _| window.scale_factor());
    let d = |p: gpui::Pixels| (f32::from(p) * scale).round();
    Command::Place(x100_preview::Rect {
        x: d(b.left()) as i32,
        y: d(b.top()) as i32,
        width: d(b.size.width) as u32,
        height: d(b.size.height) as u32,
    })
}

fn reopen_with(o: &mut Open, events: Vec<(Actor, ProjectEvent)>) {
    o.vcx.update(|window, _| window.remove_window());
    let at = START + std::time::Duration::from_secs(3 * 3600);
    o.run.seed_events(o.project, at, events);
    o.client = o.run.client();
    (o.window, o.vcx) = o.run.open(o.client.clone());
    pump_until(&mut o.vcx, "the main panel opens", |vcx| {
        bounds(vcx, "tab-strip").is_some()
    });
}

fn follow(o: &mut Open, n: u128) {
    let post = leak(format!("post-message:{}", MessageId::from_u128(n)));
    pump_until(&mut o.vcx, post, |vcx| bounds(vcx, post).is_some());
    let b = bounds(&mut o.vcx, post).unwrap();
    o.vcx.simulate_click(
        point(b.left() + px(6.), b.top() + px(9.)),
        Modifiers::none(),
    );
    pump(&mut o.vcx);
}

#[test]
fn compact_lead_opens_a_web_link_in_tabs_and_hides_it_again_on_return() {
    let (mut o, helper) = with_helper();
    let lead = o.state().project().unwrap().lead;
    let message = Message::new(MessageId::from_u128(0x705), Route::LeadToBuilder, at("one"));
    reopen_with(
        &mut o,
        vec![(Actor::Agent(lead), ProjectEvent::MessageSent(message))],
    );
    o.vcx.update(|_, cx| x100_app::zoom::set(cx, 2.));
    o.vcx.simulate_resize(size(px(900.), px(560.)));
    pump(&mut o.vcx);
    click(&mut o.vcx, "pane-lead");
    assert!(bounds(&mut o.vcx, "tab-strip").is_none());
    assert!(bounds(&mut o.vcx, "lead-orb").is_some());
    assert!(bounds(&mut o.vcx, "thread-title").is_none());
    click(&mut o.vcx, "dock-fold");
    assert!(bounds(&mut o.vcx, "thread-list-chat").unwrap().size.height >= px(80.));
    follow(&mut o, 0x705);
    assert_eq!(o.vcx.opened_url(), None);
    assert_eq!(o.item(), Some(item("one")));
    assert!(bounds(&mut o.vcx, "browser").is_some());
    let placed = place(&mut o);
    let place_again = placed.clone();
    helper.wait_for_last(&mut o.vcx, 0, "web page appears", placed);
    click(&mut o.vcx, "pane-projects");
    helper.wait_for_last(&mut o.vcx, 0, "Projects covers the page", Command::Hide);
    o.vcx.simulate_keystrokes("ctrl-tab");
    assert_eq!(o.item(), Some(item("one")));
    o.vcx.simulate_keystrokes(if cfg!(target_os = "macos") {
        "cmd-w"
    } else {
        "ctrl-w"
    });
    assert_eq!(o.items(), [item("one")]);
    click(&mut o.vcx, "pane-tabs");
    helper.wait_for_last(&mut o.vcx, 0, "Tabs shows it again", place_again);
    click(&mut o.vcx, "pane-lead");
    helper.wait_for_last(&mut o.vcx, 0, "Lead covers the page", Command::Hide);
    follow(&mut o, 0x705);
    assert_eq!(o.items(), [item("one")]);
    assert!(bounds(&mut o.vcx, "browser").is_some());
    assert_eq!(helper.started(), 1);
}

#[test]
fn a_link_in_the_chat_opens_its_page_here_once_mail_goes_out_and_the_preview_has_its_tab() {
    let (mut o, helper) = with_helper();
    let lead = o.state().project().unwrap().lead;
    let said = |n: u128, body: &str| {
        let message = Message::new(MessageId::from_u128(n), Route::LeadToBuilder, body);
        (Actor::Agent(lead), ProjectEvent::MessageSent(message))
    };
    reopen_with(
        &mut o,
        vec![
            (
                Actor::Agent(lead),
                ProjectEvent::PreviewSet {
                    url: "http://127.0.0.1:5173/".into(),
                },
            ),
            said(0x701, &at("one")),
            said(0x702, &format!("[the same page]({})", at("one"))),
            said(0x703, "[write to them](mailto:someone@example.test)"),
            said(0x704, "`http://localhost:5173/about`"),
        ],
    );
    follow(&mut o, 0x701);
    assert_eq!(o.item(), Some(item("one")));
    let placed = place(&mut o);
    let want = [load("one"), placed];
    helper.wait_for(&mut o.vcx, 0, "the page is loaded over its area", &want);
    assert_eq!(
        helper.args(0),
        format!("args --parent {WINDOW} --pages web")
    );

    click(&mut o.vcx, "tab-Agents");
    follow(&mut o, 0x702);
    assert_eq!(o.items(), [item("one")], "one tab for one address");
    assert_eq!(o.item(), Some(item("one")));
    assert_eq!(helper.started(), 1);
    assert_eq!(o.vcx.opened_url(), None, "nothing left the app");

    follow(&mut o, 0x703);
    assert_eq!(
        o.vcx.opened_url().as_deref(),
        Some("mailto:someone@example.test")
    );
    assert_eq!(o.items(), [item("one")]);

    follow(&mut o, 0x704);
    assert_eq!(o.tab(), Some(Tab::Preview));
    assert_eq!(o.items(), [item("one")], "the preview keeps its own tab");
    let url = "http://localhost:5173/about".to_owned();
    pump_until(&mut o.vcx, "the preview is at the link's page", |_| {
        helper
            .commands(1)
            .contains(&Command::Load { url: url.clone() })
    });
}

#[test]
fn a_page_names_its_tab_goes_back_opens_tabs_and_says_what_is_refused() {
    let (mut o, helper) = with_helper();
    open_page(&mut o, "start/");
    let tab = shown(&o);
    pump_until(&mut o.vcx, "the page says where it is", |_| {
        helper.commands(0).len() == 2
    });
    pump_until(&mut o.vcx, "the tab follows the page", |_| true);
    assert_eq!(title(&o, tab), "About");
    assert_eq!(o.item(), Some(item("start/about")));

    let view = page(&o);
    pump_until(&mut o.vcx, "the page has the keyboard", |vcx| {
        vcx.read(|cx| view.read(cx).has_focus())
    });
    click(&mut o.vcx, "page-back");
    click(&mut o.vcx, "page-reload");
    let mut want = vec![load("start/"), place(&mut o)];
    want.extend([Command::Blur, Command::Back, Command::Reload]);
    helper.wait_for(&mut o.vcx, 0, "back, then reload", &want);
    assert_eq!(title(&o, tab), "Home");
    click(&mut o.vcx, "page-open");
    assert_eq!(o.vcx.opened_url(), Some(at("start/")));

    open_page(&mut o, "asks");
    pump_until(&mut o.vcx, "the page's new window is a tab", |_| {
        helper.started() == 3
    });
    assert_eq!(o.items(), [item("start/"), item("asks"), item("asks/next")]);
    assert_eq!(o.item(), Some(item("asks/next")));

    assert!(bounds(&mut o.vcx, "page-said").is_none());
    open_page(&mut o, "refuses");
    pump_until(&mut o.vcx, "the refusal is on screen", |vcx| {
        bounds(vcx, "page-said").is_some()
    });
    let view = page(&o);
    let said = o.vcx.read(|cx| view.read(cx).said());
    assert_eq!(said, Some(x100_preview::Refusal::Download));
    let words = bounds(&mut o.vcx, "page-said").unwrap();
    let area = bounds(&mut o.vcx, "page").unwrap();
    assert!(words.bottom() <= area.top(), "above the page, not under it");
    let last = place(&mut o);
    helper.wait_for_last(&mut o.vcx, 3, "the page makes room for the words", last);
    o.vcx
        .executor()
        .advance_clock(std::time::Duration::from_secs(7));
    pump(&mut o.vcx);
    assert!(bounds(&mut o.vcx, "page-said").is_none(), "and they go");
}

#[test]
fn a_page_follows_the_window_and_hides_under_all_that_covers_it() {
    let (mut o, helper) = with_helper();
    open_page(&mut o, "one");
    let first = place(&mut o);
    helper.wait_for_last(&mut o.vcx, 0, "the page is placed", first.clone());

    o.vcx.simulate_resize(size(px(1100.), px(700.)));
    pump(&mut o.vcx);
    let smaller = place(&mut o);
    assert_ne!(first, smaller);
    helper.wait_for_last(&mut o.vcx, 0, "it follows the window", smaller.clone());

    click(&mut o.vcx, "model-picker");
    assert!(bounds(&mut o.vcx, "model-picker-popover").is_some());
    helper.wait_for_last(
        &mut o.vcx,
        0,
        "the picker covers the native page",
        Command::Hide,
    );
    click(&mut o.vcx, "composer-input");
    helper.wait_for_last(
        &mut o.vcx,
        0,
        "closing the picker restores the page",
        smaller.clone(),
    );
    let session = session(&o);
    session.update(&mut o.vcx, |s, cx| s.open_settings(cx));
    helper.wait_for_last(&mut o.vcx, 0, "the settings hide it", Command::Hide);
    o.vcx.simulate_keystrokes("escape");
    session.update(&mut o.vcx, |s, cx| s.close_settings(cx));
    helper.wait_for_last(&mut o.vcx, 0, "and give it back", smaller.clone());

    let (entity, project) = (session.clone(), o.project);
    o.vcx.update(|_, cx| {
        let target = x100_app::found::FileTarget::Repo {
            project,
            found: x100_proto::FoundPath {
                path: "shot.png".into(),
                from: x100_proto::FileFrom::Main,
            },
            at: None,
        };
        x100_app::lightbox::open_target(&entity, target, cx);
    });
    helper.wait_for_last(&mut o.vcx, 0, "the lightbox hides it", Command::Hide);
    session.update(&mut o.vcx, |s, cx| s.set_lightbox(None, cx));
    helper.wait_for_last(&mut o.vcx, 0, "and gives it back", smaller.clone());

    open_page(&mut o, "two");
    helper.wait_for_last(&mut o.vcx, 0, "another page's tab hides it", Command::Hide);
    helper.wait_for_last(&mut o.vcx, 1, "and is placed itself", smaller);
    click(&mut o.vcx, "tab-Tasks");
    helper.wait_for_last(&mut o.vcx, 1, "any other tab hides it", Command::Hide);

    let closed = o.main();
    let main = closed.clone();
    let id = o.vcx.read(|cx| {
        let items = main.read(cx).strip().items().map(|(id, _)| id);
        items.collect::<Vec<_>>()[0]
    });
    closed.update(&mut o.vcx, |m, cx| m.close(id, cx));
    pump_until(&mut o.vcx, "closing a tab ends its helper", |_| {
        helper.has_ended(0)
    });
    assert!(!helper.has_ended(1));
}

#[test]
fn few_pages_stay_live_and_one_that_rested_comes_back_where_it_was() {
    let (mut o, helper) = with_helper();
    let paths = ["start/", "2", "3", "4", "5", "6"];
    for (n, path) in paths.iter().enumerate() {
        open_page(&mut o, path);
        pump_until(&mut o.vcx, "the page is placed", |_| {
            helper.commands(n).len() == 2
        });
    }
    let first = o.main();
    let ids: Vec<TabId> = o
        .vcx
        .read(|cx| first.read(cx).strip().items().map(|(id, _)| id).collect());
    assert_eq!(ids.len(), 6);
    pump_until(&mut o.vcx, "the two shown longest ago rest", |_| {
        helper.has_ended(0) && helper.has_ended(1)
    });
    assert!((2..6).all(|n| !helper.has_ended(n)));
    assert_eq!(o.vcx.read(web::live), web::LIVE);

    first.update(&mut o.vcx, |m, cx| m.show(ids[0], cx));
    let want = load("start/about");
    pump_until(&mut o.vcx, "it comes back where it was", |_| {
        helper.commands(6).first() == Some(&want)
    });
    pump_until(&mut o.vcx, "the next longest ago rests", |_| {
        helper.has_ended(2)
    });
    assert_eq!(o.vcx.read(web::live), web::LIVE);
    pump_until(&mut o.vcx, "the page says its name", |_| {
        helper.commands(6).len() == 2
    });
    assert_eq!(title(&o, ids[0]), "Page about");
}

#[test]
fn where_no_page_can_show_the_tab_says_why_and_opens_the_browser() {
    let mut o = settled();
    open_page(&mut o, "one");
    assert!(bounds(&mut o.vcx, "page-elsewhere").is_some());
    assert!(bounds(&mut o.vcx, "page").is_none());
    assert!(bounds(&mut o.vcx, "page-again").is_none());
    let view = page(&o);
    assert!(o.vcx.read(|cx| view.read(cx).is_unable()));
    click(&mut o.vcx, "page-outside");
    assert_eq!(o.vcx.opened_url(), Some(at("one")));
}

#[test]
fn a_page_whose_view_stops_says_so_and_shows_again() {
    let (mut o, helper) = with_helper();
    open_page(&mut o, "dies");
    pump_until(&mut o.vcx, "the tab says the view stopped", |vcx| {
        bounds(vcx, "page-elsewhere").is_some()
    });
    assert_eq!(helper.started(), 1, "it does not start again by itself");
    assert_eq!(o.vcx.read(web::live), 0);
    click(&mut o.vcx, "page-again");
    pump_until(&mut o.vcx, "it is started again", |_| helper.started() == 2);
    assert_eq!(helper.commands(1).first(), Some(&load("dies")));
}

#[test]
fn a_restart_keeps_page_tabs_and_starts_only_the_shown_one() {
    let (mut o, helper) = with_helper();
    let folder = tempfile::tempdir().unwrap();
    let tabs = TabsFolder::at(folder.path().to_path_buf());
    o.vcx.update(|_, cx| cx.set_global(tabs));
    open_page(&mut o, "start/");
    pump_until(&mut o.vcx, "the first is where it landed", |_| {
        helper.commands(0).len() == 2
    });
    open_page(&mut o, "two");
    pump_until(&mut o.vcx, "the second is placed", |_| {
        helper.commands(1).len() == 2
    });
    reopen_with(&mut o, vec![]);
    pump_until(&mut o.vcx, "the shown page is loaded", |_| {
        helper.commands(2).first() == Some(&load("two"))
    });
    assert_eq!(o.items(), [item("start/about"), item("two")]);
    assert_eq!(o.item(), Some(item("two")));
    assert_eq!(helper.started(), 3, "the hidden one waits to be shown");
    assert!(helper.has_ended(0) && helper.has_ended(1));
}

#[test]
fn an_environments_address_opens_its_tab_from_infra_and_preview() {
    let (mut run, client, project) = Run::settings_project();
    let (window, vcx) = run.open(client.clone());
    let mut o = Open {
        run,
        client,
        project,
        window,
        vcx,
    };
    let helper = FakeHelper::new(o.run.daemon.dir.path());
    let global = helper.global();
    o.vcx.update(|_, cx| cx.set_global(global));
    let environment = Environment {
        id: EnvironmentId::from_u128(0x801),
        name: "staging".into(),
        kind: EnvironmentKind::Homebox {
            instance: "box".into(),
            project_id: "shop".into(),
            project_name: "shop".into(),
            environment: "staging".into(),
        },
        purpose: EnvironmentPurpose::Staging,
        url: Some(at("staging")),
        status: EnvironmentStatus::Active,
        http: None,
    };
    reopen_with(
        &mut o,
        vec![(Actor::Daemon, ProjectEvent::EnvironmentAdded(environment))],
    );
    for (tab, link) in [(Tab::Infra, "infra-url-0"), (Tab::Preview, "env-url-1")] {
        o.follow(tabs::Open::Tab(tab));
        pump(&mut o.vcx);
        click(&mut o.vcx, link);
        assert_eq!(o.item(), Some(item("staging")), "from {tab:?}");
        assert_eq!(o.items(), [item("staging")]);
    }
    pump_until(&mut o.vcx, "the page loads", |_| {
        helper.commands(0).first() == Some(&load("staging"))
    });
    assert_eq!(helper.started(), 1);
}

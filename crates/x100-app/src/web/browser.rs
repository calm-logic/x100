use gpui::{App, Context, Entity, EventEmitter, Subscription, Window, div, prelude::*};
use url::{Host, Url};
use x100_preview::Pages;

use super::{PageView, passes_on, toolbar};
use crate::shell::Shell;
use crate::tabs::Open;
use crate::theme;
use crate::zoom::px;

pub struct BrowserTab {
    page: Entity<PageView>,
    _opens: Subscription,
}

impl EventEmitter<Open> for BrowserTab {}

impl BrowserTab {
    pub fn new(address: String, cx: &mut Context<Self>) -> Self {
        let page = cx.new(|_| PageView::new(address, Pages::Web));
        Self {
            _opens: passes_on(&page, cx),
            page,
        }
    }

    pub fn page(&self) -> &Entity<PageView> {
        &self.page
    }
}

impl Render for BrowserTab {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .debug_selector(|| "browser".into())
            .size_full()
            .flex()
            .flex_col()
            .child(toolbar(&self.page, None, cx))
            .child(div().flex_1().min_h_0().child(self.page.clone()))
    }
}

pub fn is_web(address: &str) -> bool {
    Url::parse(address).is_ok_and(|url| matches!(url.scheme(), "http" | "https"))
}

pub fn is_same_page(a: &str, b: &str) -> bool {
    match (Url::parse(a), Url::parse(b)) {
        (Ok(a), Ok(b)) => a == b,
        _ => a == b,
    }
}

fn is_loopback(url: &Url) -> bool {
    match url.host() {
        Some(Host::Domain(name)) => name == "localhost",
        Some(Host::Ipv4(ip)) => ip.is_loopback(),
        Some(Host::Ipv6(ip)) => ip.is_loopback(),
        None => false,
    }
}

pub fn is_same_server(a: &str, b: &str) -> bool {
    let (Ok(a), Ok(b)) = (Url::parse(a), Url::parse(b)) else {
        return false;
    };
    let is_same_host = a.host() == b.host() || (is_loopback(&a) && is_loopback(&b));
    is_same_host
        && a.scheme() == b.scheme()
        && a.port_or_known_default() == b.port_or_known_default()
}

pub fn short_address(address: &str) -> String {
    let Ok(url) = Url::parse(address) else {
        return address.to_owned();
    };
    let host = url.host_str().unwrap_or_default();
    let port = url.port().map(|p| format!(":{p}")).unwrap_or_default();
    format!("{host}{port}{}", url.path().trim_end_matches('/'))
}

pub fn follow_link(address: &str, window: &mut Window, cx: &mut App) {
    let shell = window.root::<Shell>().flatten();
    let project = shell
        .as_ref()
        .filter(|_| is_web(address))
        .and_then(|shell| shell.read(cx).drawn_project());
    let (Some(shell), Some(project)) = (shell, project) else {
        return cx.open_url(address);
    };
    let open = Open::Page(address.to_owned());
    shell.update(cx, |shell, cx| shell.follow(project, open, cx));
}

pub fn address_link<V: EventEmitter<Open>>(
    id: (&'static str, usize),
    address: String,
    cx: &mut Context<V>,
) -> impl IntoElement {
    let open = Open::Page(address.clone());
    let can_open = is_web(&address);
    let name = format!("{}-{}", id.0, id.1);
    crate::widgets::reachable(crate::widgets::clickable(id))
        .debug_selector(move || name)
        .text_size(px(theme::SMALL))
        .text_color(theme::link())
        .when(can_open, |d| {
            d.on_click(cx.listener(move |_, _, _, cx| cx.emit(open.clone())))
        })
        .child(address)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_previews_server_is_known_by_any_name_of_this_computer() {
        let preview = "http://127.0.0.1:5173/";
        for same in [
            "http://127.0.0.1:5173/a?b#c",
            "http://localhost:5173",
            "http://[::1]:5173/",
        ] {
            assert!(is_same_server(preview, same), "{same}");
        }
        for other in [
            "http://127.0.0.1:5174/",
            "https://127.0.0.1:5173/",
            "http://example.test:5173/",
            "nonsense",
        ] {
            assert!(!is_same_server(preview, other), "{other}");
        }
        assert!(is_same_server("http://a.test/", "http://a.test:80/x"));
    }

    #[test]
    fn a_page_without_a_title_is_called_by_its_server_and_path() {
        assert_eq!(short_address("https://example.test/"), "example.test");
        assert_eq!(
            short_address("http://127.0.0.1:5173/docs/a?b=1"),
            "127.0.0.1:5173/docs/a"
        );
    }
}

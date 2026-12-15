use serde::{Deserialize, Serialize};
use url::Url;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Pages {
    Web,
    Document,
}

impl Pages {
    pub const ALL: [Pages; 2] = [Pages::Web, Pages::Document];

    pub fn name(self) -> &'static str {
        match self {
            Pages::Web => "web",
            Pages::Document => "document",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Refusal {
    Address,
    Download,
    Window,
    Permission,
    File,
}

impl Refusal {
    pub fn words(self) -> &'static str {
        match self {
            Refusal::Address => "x100 opens only web addresses from a page.",
            Refusal::Download => {
                "x100 does not download files. Open the page in your browser for that."
            }
            Refusal::Window => "x100 kept the page from opening a window by itself.",
            Refusal::Permission => "x100 does not give a page your camera, place or notifications.",
            Refusal::File => "x100 does not hand your files to a page.",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Answer {
    Go,
    Tab,
    Refuse(Refusal),
}

#[derive(Debug, Clone)]
pub struct Rules {
    pages: Pages,
    home: Option<Url>,
}

impl Rules {
    pub fn new(pages: Pages) -> Self {
        Self { pages, home: None }
    }

    pub fn app_loads(&mut self, address: &str) -> Answer {
        let Ok(url) = Url::parse(address) else {
            return Answer::Refuse(Refusal::Address);
        };
        let is_taken = match self.pages {
            Pages::Web => is_web(&url),
            Pages::Document => is_web(&url) || url.scheme() == "file",
        };
        if !is_taken {
            return Answer::Refuse(Refusal::Address);
        }
        self.home = Some(url);
        Answer::Go
    }

    pub fn page_goes(&self, address: &str, by_user: bool) -> Answer {
        let Ok(url) = Url::parse(address) else {
            return Answer::Refuse(Refusal::Address);
        };
        if matches!(url.scheme(), "about" | "data" | "blob") {
            return Answer::Go;
        }
        match self.pages {
            Pages::Web if is_web(&url) => Answer::Go,
            Pages::Document if self.is_home(&url) => Answer::Go,
            _ => self.page_opens(address, by_user),
        }
    }

    pub fn page_opens(&self, address: &str, by_user: bool) -> Answer {
        match Url::parse(address) {
            Ok(url) if !is_web(&url) => Answer::Refuse(Refusal::Address),
            Ok(_) if by_user => Answer::Tab,
            _ => Answer::Refuse(Refusal::Window),
        }
    }

    fn is_home(&self, url: &Url) -> bool {
        let Some(home) = &self.home else {
            return false;
        };
        if home.scheme() != "file" {
            return home.origin() == url.origin();
        }
        let folder = home
            .path()
            .rsplit_once('/')
            .map_or("", |(folder, _)| folder);
        let is_inside = url.path().strip_prefix(folder);
        url.scheme() == "file"
            && url.host_str() == home.host_str()
            && is_inside.is_some_and(|rest| rest.starts_with('/'))
            && !url.path().to_ascii_lowercase().contains("%2f")
    }
}

fn is_web(url: &Url) -> bool {
    matches!(url.scheme(), "http" | "https")
}

#[cfg(test)]
mod tests {
    use super::*;

    const ELSEWHERE: [&str; 8] = [
        "file:///etc/passwd",
        "mailto:a@example.test",
        "x100://project",
        "ms-settings:privacy",
        "ftp://example.test/a",
        "javascript:alert(1)",
        "view-source:http://example.test/",
        "not an address",
    ];

    #[test]
    fn a_web_page_goes_anywhere_on_the_web_and_nowhere_else() {
        let mut rules = Rules::new(Pages::Web);
        assert_eq!(rules.app_loads("http://127.0.0.1:5173/"), Answer::Go);
        for address in ["https://example.test/a?b#c", "http://localhost:8080/"] {
            for by_user in [true, false] {
                assert_eq!(rules.page_goes(address, by_user), Answer::Go);
            }
        }
        for address in ["about:blank", "data:text/html,hi", "blob:http://a.test/1"] {
            assert_eq!(rules.page_goes(address, false), Answer::Go);
        }
        for address in ELSEWHERE {
            for by_user in [true, false] {
                assert!(
                    matches!(rules.page_goes(address, by_user), Answer::Refuse(_)),
                    "{address}"
                );
                assert!(
                    matches!(rules.page_opens(address, by_user), Answer::Refuse(_)),
                    "{address}"
                );
            }
            assert!(matches!(rules.app_loads(address), Answer::Refuse(_)));
        }
    }

    #[test]
    fn a_window_the_builder_asked_for_is_a_tab_and_one_they_did_not_is_refused() {
        let rules = Rules::new(Pages::Web);
        let address = "https://example.test/";
        assert_eq!(rules.page_opens(address, true), Answer::Tab);
        assert_eq!(
            rules.page_opens(address, false),
            Answer::Refuse(Refusal::Window)
        );
    }

    #[test]
    fn a_document_stays_in_its_own_folder_and_its_links_open_as_tabs() {
        let mut rules = Rules::new(Pages::Document);
        let own = "file:///work/site/dist/index.html";
        assert!(matches!(rules.page_goes(own, false), Answer::Refuse(_)));
        assert_eq!(rules.app_loads(own), Answer::Go);
        for inside in [
            own,
            "file:///work/site/dist/index.html#a",
            "file:///work/site/dist/a/b.html",
        ] {
            assert_eq!(rules.page_goes(inside, false), Answer::Go, "{inside}");
        }
        for outside in [
            "file:///work/site/.env",
            "file:///work/site/dist/../.env",
            "file:///work/site/dist-old/a.html",
            "file:///work/site/dist/%2e%2e/.env",
            "file:///work/site/dist/..%2f.env",
            "file://other/work/site/dist/a.html",
        ] {
            assert!(
                matches!(rules.page_goes(outside, true), Answer::Refuse(_)),
                "{outside}"
            );
        }
        assert_eq!(rules.page_goes("https://example.test/", true), Answer::Tab);
        assert_eq!(
            rules.page_goes("https://example.test/", false),
            Answer::Refuse(Refusal::Window)
        );
    }

    #[test]
    fn a_document_served_by_the_app_stays_with_its_server() {
        let mut rules = Rules::new(Pages::Document);
        assert_eq!(
            rules.app_loads("http://127.0.0.1:4000/k/player"),
            Answer::Go
        );
        assert_eq!(
            rules.page_goes("http://127.0.0.1:4000/k/media", false),
            Answer::Go
        );
        assert_eq!(rules.page_goes("http://127.0.0.1:4001/", true), Answer::Tab);
    }
}

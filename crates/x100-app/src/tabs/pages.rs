use std::collections::HashMap;

use gpui::{App, Context, Entity, prelude::*};

use super::views::Held;
use super::{Item, MainPanel, Tab, TabId, Title};
use crate::preview::PreviewView;
use crate::web::{self, BrowserTab, PageEvent};

impl MainPanel {
    pub(super) fn open_page(&mut self, address: String, cx: &mut Context<Self>) {
        let preview = self.state(cx, |p| p.project().and_then(|p| p.preview.clone()));
        let is_preview = preview
            .flatten()
            .is_some_and(|preview| web::is_same_server(&preview, &address));
        if !is_preview {
            return self.open_item(Item::Page(address), cx);
        }
        let id = TabId::Core(Tab::Preview);
        self.show(id, cx);
        if let Ok(preview) = self.view(id, cx).downcast::<PreviewView>() {
            preview.update(cx, |p, cx| p.go(address, cx));
        }
    }

    pub(super) fn browser(&self, id: TabId, address: String, cx: &mut Context<Self>) -> Held {
        let tab = cx.new(|cx| BrowserTab::new(address, cx));
        let page = tab.read(cx).page().clone();
        let moved = cx.subscribe(&page, move |this, page, event, cx| {
            if *event == PageEvent::Moved {
                let address = page.read(cx).address().to_owned();
                this.strip.change(id, Item::Page(address));
                this.settle(cx);
            }
        });
        let mut held = Self::hold(tab, cx);
        held.also(moved);
        held
    }

    pub(super) fn name_pages(&self, titles: &mut HashMap<TabId, Title>, cx: &App) {
        for (id, title) in titles {
            let tab: Option<Entity<BrowserTab>> = self.held(*id);
            let Some(tab) = tab else { continue };
            if let Some(name) = tab.read(cx).page().read(cx).title() {
                title.text = name.split_whitespace().collect::<Vec<_>>().join(" ");
            }
        }
    }
}

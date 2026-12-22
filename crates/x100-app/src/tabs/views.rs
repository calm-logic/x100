use gpui::{AnyView, Context, Entity, EventEmitter, Subscription, prelude::*};
use x100_core::comment::Target;

use super::{Item, MainPanel, Open, Tab, TabId};
use crate::agents::RunView;
use crate::budget::BudgetTab;
use crate::detail::{DetailView, Subject};
use crate::found::FileTarget;
use crate::git::GitView;
use crate::infra::InfraView;
use crate::log::LogView;
use crate::preview::PreviewView;
use crate::review::ReviewView;
use crate::settings::SettingsView;
use crate::specs::SpecsView;
use crate::tasks::TasksView;
use crate::thread::ThreadView;
use crate::viewer::{FileEvent, FileView};

pub(super) struct Held {
    pub view: AnyView,
    _subscriptions: Vec<Subscription>,
}

impl Held {
    pub(super) fn also(&mut self, subscription: Subscription) {
        self._subscriptions.push(subscription);
    }
}

impl MainPanel {
    pub(super) fn hold<V: Render + EventEmitter<Open>>(
        view: Entity<V>,
        cx: &mut Context<Self>,
    ) -> Held {
        let opens = cx.subscribe(&view, |this, _, open: &Open, cx| {
            this.follow(open.clone(), cx);
        });
        Held {
            view: view.into(),
            _subscriptions: vec![opens],
        }
    }

    pub(super) fn file(&self, id: TabId, target: FileTarget, cx: &mut Context<Self>) -> Held {
        let session = self.session.clone();
        let view = cx.new(|cx| FileView::new(session, target, cx));
        let media = cx.subscribe(&view, move |this, view, _: &FileEvent, cx| {
            let session = this.session.read(cx);
            let is_free = session.selected() == Some(this.project)
                && session.lightbox().is_none()
                && this.strip.shown() == Some(id);
            if !is_free {
                return;
            }
            if let Some(loaded) = view.read(cx).media().cloned() {
                crate::lightbox::open_loaded(&this.session, loaded, cx);
                this.close(id, cx);
            }
        });
        let mut held = Self::hold(view, cx);
        held.also(media);
        held
    }

    fn make(&self, id: TabId, cx: &mut Context<Self>) -> Held {
        let (session, project) = (self.session.clone(), self.project);
        let only = |view: AnyView| Held {
            view,
            _subscriptions: Vec::new(),
        };
        let tab = match id {
            TabId::Core(tab) => tab,
            TabId::Item(_) => return self.make_item(id, cx),
        };
        match tab {
            Tab::Specs => Self::hold(
                cx.new(|_| SpecsView::new(session, project, self.spec_list.clone())),
                cx,
            ),
            Tab::Tasks => Self::hold(cx.new(|cx| TasksView::new(session, project, cx)), cx),
            Tab::Log => Self::hold(cx.new(|cx| LogView::new(session, project, cx)), cx),
            Tab::Budget => Self::hold(cx.new(|cx| BudgetTab::new(session, project, cx)), cx),
            Tab::Preview => Self::hold(cx.new(|cx| PreviewView::new(session, project, cx)), cx),
            Tab::Infra => Self::hold(cx.new(|cx| InfraView::new(session, project, cx)), cx),
            Tab::Settings => only(cx.new(|cx| SettingsView::new(session, project, cx)).into()),
        }
    }

    fn make_item(&self, id: TabId, cx: &mut Context<Self>) -> Held {
        let (session, project) = (self.session.clone(), self.project);
        let item = self.strip.item(id).cloned().expect("an open item's tab");
        let thread = |on: Target, cx: &mut Context<Self>| {
            let view = cx.new(|cx| ThreadView::new(session.clone(), project, on, cx));
            Self::hold(view, cx)
        };
        let detail = |subject: Subject, cx: &mut Context<Self>| {
            let view = cx.new(|cx| DetailView::new(session.clone(), project, subject, cx));
            Self::hold(view, cx)
        };
        match item {
            Item::Task(task) => thread(Target::Task(task), cx),
            Item::Discussion(file) => thread(Target::File(file), cx),
            Item::Review(task) => {
                Self::hold(cx.new(|cx| ReviewView::new(session, project, task, cx)), cx)
            }
            Item::Run(key) => {
                let drafts = self.drafts.clone();
                let child = key.is_child();
                let dock = self
                    .lead_dock
                    .as_ref()
                    .filter(|_| child && self.lead == Some(key.agent))
                    .and_then(|d| d.upgrade());
                let view = cx.new(|cx| RunView::new(session, project, key, drafts, dock, cx));
                let pane = view.read(cx).pane().clone();
                let mut held = Self::hold(view, cx);
                if child {
                    let mut previous = None;
                    held.also(cx.observe(&pane, move |this, pane, cx| {
                        let title = pane.read(cx).title_text(cx);
                        if title != previous {
                            previous = title;
                            this.retitle(cx);
                        }
                    }));
                }
                held
            }
            Item::File(target) => self.file(id, target, cx),
            Item::Page(address) => self.browser(id, address, cx),
            Item::Skill(name) => detail(Subject::Skill(name), cx),
            Item::Event(seq) => detail(Subject::Event(seq), cx),
            Item::Git(place) => {
                Self::hold(cx.new(|cx| GitView::new(session, project, place, cx)), cx)
            }
        }
    }

    pub(super) fn view(&mut self, id: TabId, cx: &mut Context<Self>) -> AnyView {
        if let Some(held) = self.views.get(&id) {
            return held.view.clone();
        }
        let held = self.make(id, cx);
        let view = held.view.clone();
        self.views.insert(id, held);
        view
    }
}

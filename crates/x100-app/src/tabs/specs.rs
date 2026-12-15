use std::collections::BTreeSet;
use std::rc::Rc;

use gpui::Context;
use x100_client::spec_files::NO_SPECS;

use super::{MainPanel, Tab, TabId};
use crate::found::FileTarget;
use crate::notice::Outcome;
use crate::specs::SpecsView;

impl MainPanel {
    pub(super) fn open_spec(
        &mut self,
        path: String,
        heading: Option<String>,
        cx: &mut Context<Self>,
    ) {
        if self.spec_files.shown() {
            return self.open_listed_spec(path, heading, cx);
        }
        self.look_for_specs(cx);
        if self.spec_files.reading() {
            self.spec_waiting = Some((path, heading));
        } else {
            self.open_listed_spec(path, heading, cx);
        }
    }

    fn open_listed_spec(&mut self, path: String, heading: Option<String>, cx: &mut Context<Self>) {
        if self.spec_files.shown() {
            return self.open_file(FileTarget::main(self.project, path, heading), cx);
        }
        self.spec_notice = Some(Outcome::Unavailable(NO_SPECS.into()));
        cx.notify();
    }

    pub(super) fn look_for_specs(&mut self, cx: &mut Context<Self>) {
        if self.spec_files.reading() {
            self.specs_moved = true;
            return;
        }
        self.spec_files.forget();
        self.read_spec_files(cx);
    }

    pub(super) fn read_spec_files(&mut self, cx: &mut Context<Self>) {
        let due = self
            .session
            .read(cx)
            .project(self.project, |p, _| self.spec_files.due(p));
        let Some(Some(at)) = due else {
            return;
        };
        let client = self.session.read(cx).client().clone();
        let project = self.project;
        self._spec_read = Some(cx.spawn(async move |this, cx| {
            let result = client.request(x100_proto::ListSpecs { project }).await;
            let _ = this.update(cx, |this, cx| {
                if !this.spec_files.reading() {
                    return;
                }
                this.spec_files.arrived(&at, result.as_ref());
                let list = Rc::new(result.map_err(|e| e.to_string()));
                this.spec_list = Some(list.clone());
                if let Some(view) = this.tab_view::<SpecsView>(Tab::Specs) {
                    view.update(cx, |v, cx| v.update_list(list, cx));
                }
                this.find_absent(cx);
                if std::mem::take(&mut this.awaits_specs) {
                    this.strip.show(TabId::Core(Tab::Specs));
                }
                this.settle(cx);
                if std::mem::take(&mut this.specs_moved) {
                    return this.look_for_specs(cx);
                }
                if let Some((path, heading)) = this.spec_waiting.take() {
                    this.open_listed_spec(path, heading, cx);
                }
            });
        }));
    }

    pub(super) fn find_absent(&mut self, cx: &mut Context<Self>) {
        let specs = self.spec_files.shown();
        let Some(absent) = self.state(cx, |p| {
            let mut absent = BTreeSet::new();
            if !crate::infra::has_infra(p) {
                absent.insert(Tab::Infra);
            }
            if !specs || !p.project().is_some_and(|p| p.settings.specs) {
                absent.insert(Tab::Specs);
            }
            absent
        }) else {
            return;
        };
        let before = self.strip.tabs();
        self.strip.set_absent(absent);
        if self.strip.tabs() != before {
            self.reveal_shown();
        }
        self.settle(cx);
    }
}

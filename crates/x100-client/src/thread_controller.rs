use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::time::Duration;

use x100_core::fold::ProjectState;
use x100_core::id::{AgentId, ProjectId, RunId};
use x100_core::thread::{ItemBody, Pos, ThreadAddress, ThreadInfo, ThreadItem, ThreadKey, View};

use crate::thread_view::{self as tv, Runs};
use crate::{Client, ClientError, ThreadStream};

pub trait Adapter {
    type Handle;

    fn list(&mut self, agent: AgentId);

    fn follow(&mut self, key: ThreadKey) -> Self::Handle;

    fn follow_lead(&mut self) -> Self::Handle;

    fn read_older(&mut self, key: ThreadKey) -> Self::Handle;
}

struct Followed<H> {
    key: ThreadKey,
    view: View,
    notice: Option<String>,
    _handle: H,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Synced {
    pub switched: bool,
    pub ended: bool,
}

pub struct ThreadController<H> {
    agent: AgentId,
    only: Option<RunId>,
    infos: Vec<ThreadInfo>,
    listed: bool,
    listing: Option<bool>,
    run: Option<ThreadKey>,
    path: Vec<ThreadKey>,
    loaded: Option<Followed<H>>,
    concurrent: HashMap<ThreadKey, Followed<H>>,
    history: HashMap<ThreadKey, View>,
    reading: Option<H>,
    history_error: Option<String>,
    expanded: HashMap<Option<ThreadKey>, HashSet<String>>,
    reveal: Option<ThreadKey>,
    lead: View,
    lead_follow: Option<H>,
}

impl<H> ThreadController<H> {
    pub fn new(agent: AgentId) -> Self {
        Self {
            agent,
            only: None,
            infos: Vec::new(),
            listed: false,
            listing: None,
            run: None,
            path: Vec::new(),
            loaded: None,
            concurrent: HashMap::new(),
            history: HashMap::new(),
            reading: None,
            history_error: None,
            expanded: HashMap::new(),
            reveal: None,
            lead: View::default(),
            lead_follow: None,
        }
    }

    pub fn for_run(key: ThreadKey) -> Self {
        let mut controller = Self::new(key.agent);
        controller.only = Some(key.run);
        controller.run = Some(key.parent());
        if key.is_child() {
            controller.path.push(key);
        }
        controller
    }

    pub fn agent(&self) -> AgentId {
        self.agent
    }

    pub fn only(&self) -> Option<RunId> {
        self.only
    }

    pub fn relist(&mut self, io: &mut impl Adapter<Handle = H>) {
        if let Some(again) = &mut self.listing {
            *again = true;
            return;
        }
        self.listing = Some(false);
        io.list(self.agent);
    }

    pub fn listed(
        &mut self,
        threads: Option<Vec<ThreadInfo>>,
        io: &mut impl Adapter<Handle = H>,
    ) -> bool {
        let again = self.listing.take().unwrap_or(false);
        let fresh = threads.is_some();
        if let Some(mut threads) = threads {
            threads.retain(|i| self.only.is_none_or(|run| i.key.run == run));
            self.listed = true;
            self.history.retain(|key, _| {
                let old = self.infos.iter().find(|i| &i.key == key);
                let new = threads.iter().find(|i| &i.key == key);
                new.is_some() && old == new
            });
            self.infos = threads;
            self.infos.sort_by_key(|info| (info.started, info.key.run));
        }
        if again {
            self.relist(io);
        }
        fresh
    }

    pub fn infos(&self) -> &[ThreadInfo] {
        &self.infos
    }

    pub fn info(&self, key: &ThreadKey) -> Option<&ThreadInfo> {
        self.infos.iter().find(|i| &i.key == key)
    }

    pub fn runs(&self, p: &ProjectState) -> Runs {
        let work: Vec<ThreadInfo> = self
            .infos
            .iter()
            .filter(|i| self.only.is_some() || tv::is_work(p, &i.key))
            .cloned()
            .collect();
        tv::runs(&work)
    }

    pub fn root(&self, runs: &Runs) -> Option<ThreadKey> {
        self.run
            .clone()
            .or_else(|| runs.current().map(|t| t.key.clone()))
    }

    pub fn pinned_run(&self) -> Option<&ThreadKey> {
        self.run.as_ref()
    }

    pub fn path(&self) -> &[ThreadKey] {
        &self.path
    }

    pub fn shown_key(&self, runs: &Runs) -> Option<ThreadKey> {
        self.path.last().cloned().or_else(|| self.root(runs))
    }

    pub fn trail(&self, runs: &Runs) -> Vec<ThreadKey> {
        self.root(runs)
            .into_iter()
            .chain(self.path.iter().cloned())
            .collect()
    }

    pub fn has_terminal(&self, runs: &Runs) -> bool {
        self.root(runs)
            .and_then(|k| self.info(&k))
            .is_some_and(|i| i.terminal)
    }

    pub fn view(&self) -> Option<&View> {
        self.loaded.as_ref().map(|l| &l.view)
    }

    pub fn loaded_key(&self) -> Option<&ThreadKey> {
        self.loaded.as_ref().map(|l| &l.key)
    }

    pub fn prior_view(&self, key: &ThreadKey) -> Option<&View> {
        self.concurrent
            .get(key)
            .map(|l| &l.view)
            .or_else(|| self.history.get(key))
    }

    pub fn view_of(&self, key: &ThreadKey) -> Option<&View> {
        self.loaded
            .as_ref()
            .filter(|l| &l.key == key)
            .map(|l| &l.view)
            .or_else(|| self.prior_view(key))
    }

    pub fn sync(&mut self, runs: &Runs, io: &mut impl Adapter<Handle = H>) -> Synced {
        let mut synced = Synced::default();
        if let Some(run) = &self.run
            && self.listed
            && self.info(run).is_none()
        {
            self.run = None;
            self.path.clear();
        }
        let root = self.root(runs);
        if self.path.first().is_some_and(|k| Some(k.parent()) != root) {
            self.path.clear();
        }
        let want = self.shown_key(runs);
        if self.loaded_key() != want.as_ref() {
            self.load(want, io);
            synced.switched = true;
        }
        if !self.path.is_empty() {
            return synced;
        }
        let ended: Vec<ThreadKey> = self
            .concurrent
            .keys()
            .filter(|key| !runs.active.iter().any(|run| &run.key == *key))
            .cloned()
            .collect();
        for key in ended {
            if let Some(done) = self.concurrent.remove(&key) {
                self.history.insert(key, done.view);
                synced.ended = true;
            }
        }
        for run in &runs.active {
            if self.loaded_key() != Some(&run.key) && !self.concurrent.contains_key(&run.key) {
                let live = Self::followed(run.key.clone(), io);
                self.concurrent.insert(run.key.clone(), live);
            }
        }
        synced
    }

    fn load(&mut self, key: Option<ThreadKey>, io: &mut impl Adapter<Handle = H>) {
        if let Some(old) = self.loaded.take()
            && !old.key.is_child()
            && !old.view.blocks.is_empty()
        {
            self.history.insert(old.key, old.view);
        }
        let Some(key) = key else { return };
        let followed = match self.concurrent.remove(&key) {
            Some(live) => live,
            None => Self::followed(key, io),
        };
        self.loaded = Some(followed);
    }

    fn followed(key: ThreadKey, io: &mut impl Adapter<Handle = H>) -> Followed<H> {
        Followed {
            _handle: io.follow(key.clone()),
            key,
            view: View::default(),
            notice: None,
        }
    }

    fn followed_mut(&mut self, key: &ThreadKey) -> Option<&mut Followed<H>> {
        self.loaded
            .as_mut()
            .filter(|l| &l.key == key)
            .or_else(|| self.concurrent.get_mut(key))
    }

    pub fn following(&mut self, key: &ThreadKey, notice: Option<String>) -> bool {
        let Some(followed) = self.followed_mut(key) else {
            return false;
        };
        if followed.notice == notice {
            return false;
        }
        followed.notice = notice;
        true
    }

    pub fn follow_notice(&self) -> Option<&str> {
        self.loaded.as_ref().and_then(|l| l.notice.as_deref())
    }

    pub fn rows(
        &mut self,
        key: &ThreadKey,
        rows: impl IntoIterator<Item = ThreadItem>,
        io: &mut impl Adapter<Handle = H>,
    ) -> bool {
        let Some(followed) = self.followed_mut(key) else {
            return false;
        };
        let mut stands = false;
        for row in rows {
            stands |= matches!(
                &row.body,
                ItemBody::SubagentStart { .. }
                    | ItemBody::SubagentEnd { .. }
                    | ItemBody::TurnEnded { .. }
                    | ItemBody::TurnStarted
            );
            followed.view.push(row);
        }
        if stands {
            self.relist(io);
        }
        true
    }

    fn fold_bucket(key: &ThreadKey) -> Option<ThreadKey> {
        key.is_child().then(|| key.clone())
    }

    pub fn is_open(&self, key: &str) -> bool {
        self.loaded
            .as_ref()
            .and_then(|l| self.expanded.get(&Self::fold_bucket(&l.key)))
            .is_some_and(|open| open.contains(key))
    }

    pub fn toggle(&mut self, key: &str) -> bool {
        let Some(thread) = self.loaded_key().cloned() else {
            return false;
        };
        let open = self.expanded.entry(Self::fold_bucket(&thread)).or_default();
        if !open.remove(key) {
            open.insert(key.to_owned());
        }
        true
    }

    pub fn select_run(&mut self, key: ThreadKey) {
        self.run = Some(key.clone());
        self.path.clear();
        self.reveal = Some(key);
    }

    pub fn revealing(&self) -> Option<&ThreadKey> {
        self.reveal.as_ref()
    }

    pub fn revealed(&mut self) {
        self.reveal = None;
    }

    pub fn follow_newest(&mut self) -> bool {
        self.path.is_empty() && self.only.is_none() && self.run.take().is_some()
    }

    pub fn child_key(&self, row: &str, call: &str, runs: &Runs) -> Option<ThreadKey> {
        let owner = self
            .infos
            .iter()
            .find(|i| !i.key.is_child() && row.starts_with(&format!("{}:subagent:", i.key)))
            .map(|i| i.key.clone());
        let parent = owner.or_else(|| self.shown_key(runs))?;
        (!parent.is_child()).then(|| parent.child(call.to_owned()))
    }

    pub fn open_child(&mut self, row: &str, call: &str, runs: &Runs) -> bool {
        let Some(child) = self.child_key(row, call, runs) else {
            return false;
        };
        self.run = Some(child.parent());
        self.path.push(child);
        true
    }

    pub fn back(&mut self) -> bool {
        if self.path.is_empty() {
            return false;
        }
        self.go_to(self.path.len() - 1);
        true
    }

    pub fn go_to(&mut self, depth: usize) {
        self.path.truncate(depth);
        if self.path.is_empty() && self.only.is_none() {
            self.run = None;
        }
    }

    pub fn read_older(&mut self, runs: &Runs, io: &mut impl Adapter<Handle = H>) {
        if !self.path.is_empty() || self.reading.is_some() {
            return;
        }
        let Some(root) = self.root(runs) else { return };
        let next = runs
            .active
            .iter()
            .chain(&runs.earlier)
            .filter(|info| {
                info.key != root
                    && !self.history.contains_key(&info.key)
                    && !self.concurrent.contains_key(&info.key)
            })
            .max_by_key(|info| {
                (
                    self.reveal.as_ref() == Some(&info.key),
                    info.started,
                    info.key.run,
                )
            });
        let Some(info) = next else { return };
        self.reading = Some(io.read_older(info.key.clone()));
    }

    pub fn older_arrived(&mut self, key: ThreadKey, result: Result<View, String>) {
        self.reading = None;
        self.history_error = None;
        match result {
            Ok(view) => {
                self.history.insert(key, view);
            }
            Err(error) => self.history_error = Some(error),
        }
    }

    pub fn history_error(&self) -> Option<&str> {
        self.history_error.as_deref()
    }

    pub fn clear_history_error(&mut self) {
        self.history_error = None;
    }

    pub fn follow_lead(&mut self, io: &mut impl Adapter<Handle = H>) {
        if self.lead_follow.is_none() {
            self.lead_follow = Some(io.follow_lead());
        }
    }

    pub fn lead_view(&self) -> &View {
        &self.lead
    }

    pub fn lead_rows(&mut self, rows: impl IntoIterator<Item = ThreadItem>) {
        for row in rows {
            self.lead.push(row);
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Delivery {
    Open,
    Rows(Vec<ThreadItem>),
    Lost(String),
}

fn backoff(tries: u32) -> Duration {
    Duration::from_millis(500u64 << tries.saturating_sub(1).min(6)).min(Duration::from_secs(30))
}

pub async fn follow<S: Future<Output = ()>>(
    client: &Client,
    project: ProjectId,
    thread: ThreadAddress,
    sleep: impl Fn(Duration) -> S,
    deliver: impl FnMut(Delivery) -> bool,
) {
    let open = move |after| client.follow_thread(project, thread.clone(), after);
    follow_with(open, sleep, deliver).await;
}

async fn follow_with<O, S>(
    mut open: impl FnMut(Option<Pos>) -> O,
    sleep: impl Fn(Duration) -> S,
    mut deliver: impl FnMut(Delivery) -> bool,
) where
    O: Future<Output = Result<ThreadStream, ClientError>>,
    S: Future<Output = ()>,
{
    let mut after: Option<Pos> = None;
    let mut tries = 0u32;
    loop {
        let why = match open(after).await {
            Ok(mut stream) => {
                tries = 0;
                if !deliver(Delivery::Open) {
                    return;
                }
                let mut batch = Vec::new();
                while stream.next_batch(&mut batch).await > 0 {
                    if let Some((cursor, _)) = batch.last() {
                        after = *cursor;
                    }
                    let rows = batch.drain(..).map(|(_, row)| row).collect();
                    if !deliver(Delivery::Rows(rows)) {
                        return;
                    }
                }
                "its subscription ended".to_owned()
            }
            Err(e) => e.to_string(),
        };
        tries += 1;
        if !deliver(Delivery::Lost(why)) {
            return;
        }
        sleep(backoff(tries)).await;
    }
}

#[cfg(test)]
mod tests;

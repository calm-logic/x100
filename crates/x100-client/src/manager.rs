use std::collections::{BTreeSet, HashMap};
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use serde_json::Value;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, Lines};
use tokio::sync::{mpsc, oneshot};
use x100_core::id::ProjectId;
use x100_core::thread::ThreadItem;
use x100_proto::{
    BUILD, Call, ClosedBecause, Cursor, ErrorCode, EventNotice, Hello, Id, Message, Method,
    Mismatch, Notice, PROTOCOL_VERSION, Request, Response, Subscribe, SubscribeTerminal,
    SubscribeThread, Subscribed, SubscriptionId,
};

use crate::transport::{Connection, Reader};
use crate::{Awaiting, Change, ClientError, Cmd, Held, Options, Shared, Target};

type Reply = oneshot::Sender<Result<Value, ClientError>>;

struct Manager {
    options: Options,
    shared: std::sync::Arc<Shared>,
    cmds: mpsc::UnboundedReceiver<Cmd>,
    followers: HashMap<u64, Target>,
    next_follower: u64,
    replaced: bool,
    rechecks: Vec<oneshot::Sender<()>>,
    only: Option<BTreeSet<ProjectId>>,
}

struct Conn {
    lines: Lines<BufReader<Reader>>,
    writer: mpsc::UnboundedSender<String>,
    pending: HashMap<u64, Reply>,
    next_id: u64,
    events: Option<SubscriptionId>,
    follows: HashMap<SubscriptionId, u64>,
    lagged: bool,
    lagged_follows: Vec<u64>,
}

enum End {
    Closed,
    Lost,
    Refused,
    Replacing,
}

enum Handshake {
    Ready,
    Replacing,
}

pub(crate) async fn run(
    options: Options,
    shared: std::sync::Arc<Shared>,
    cmds: mpsc::UnboundedReceiver<Cmd>,
    ready: oneshot::Sender<Result<(), ClientError>>,
) {
    let mut m = Manager {
        only: options.on_demand.then(BTreeSet::new),
        options,
        shared,
        cmds,
        followers: HashMap::new(),
        next_follower: 0,
        replaced: false,
        rechecks: Vec::new(),
    };
    let mut ready = Some(ready);
    let mut pause = Duration::from_millis(25);
    loop {
        let Some(stream) = m.connect(&mut ready).await else {
            if let Some(r) = ready.take() {
                let _ = r.send(Err(ClientError::Closed));
            }
            return;
        };
        match m.session(stream, &mut ready).await {
            End::Closed => return,
            End::Lost => {
                m.announce(Change::Connection { connected: false });
                pause = Duration::from_millis(25);
            }
            End::Refused => pause = (pause * 2).min(Duration::from_secs(2)),
            End::Replacing => pause = Duration::from_millis(100),
        }
        if !m.rest(pause).await {
            return;
        }
    }
}

impl Manager {
    fn announce(&self, change: Change) {
        if let Change::Connection { connected } = change {
            self.shared.connected.store(connected, Ordering::SeqCst);
        }
        let _ = self.shared.changes.send(change);
    }

    fn settled(&mut self) {
        for done in self.rechecks.drain(..) {
            let _ = done.send(());
        }
    }

    async fn rest(&mut self, pause: Duration) -> bool {
        let nap = tokio::time::sleep(pause);
        tokio::pin!(nap);
        loop {
            tokio::select! {
                () = &mut nap => return true,
                cmd = self.cmds.recv() => match cmd {
                    None | Some(Cmd::Close) => return false,
                    Some(Cmd::Recheck(done)) => {
                        self.rechecks.push(done);
                        return true;
                    }
                    Some(cmd) => self.offline(cmd),
                },
            }
        }
    }

    fn awaiting(&self, step: Awaiting) {
        if !self.shared.have_snapshot.load(Ordering::SeqCst) {
            self.shared
                .awaiting
                .store(Awaiting::code(Some(step)), Ordering::SeqCst);
        }
    }

    fn tried(&self, why: String) {
        if !self.shared.have_snapshot.load(Ordering::SeqCst) {
            *self.shared.last_error.lock().expect("last error lock") = Some(why);
        }
    }

    async fn connect(
        &mut self,
        ready: &mut Option<oneshot::Sender<Result<(), ClientError>>>,
    ) -> Option<Connection> {
        let mut backoff = Duration::from_millis(25);
        let mut launched: Option<Instant> = None;
        let mut spawned: Option<tokio::process::Child> = None;
        self.awaiting(Awaiting::Connection);
        loop {
            match self.options.transport.open().await {
                Ok(stream) => return Some(stream),
                Err(e) => {
                    use std::io::ErrorKind::{ConnectionRefused, NotFound};
                    let nothing_there = matches!(e.kind(), NotFound | ConnectionRefused);
                    if spawned
                        .as_mut()
                        .is_some_and(|c| c.try_wait().ok().flatten().is_some())
                    {
                        launched = None;
                        spawned = None;
                    }
                    if nothing_there
                        && launched.is_none_or(|t| t.elapsed() > Duration::from_secs(3))
                        && let Some(started) = self.options.transport.start_daemon()
                    {
                        launched = Some(Instant::now());
                        match started {
                            Ok(child) => spawned = Some(child),
                            Err(e) => {
                                if let Some(r) = ready.take() {
                                    let _ = r.send(Err(ClientError::NoDaemon(e)));
                                }
                                return None;
                            }
                        }
                    }
                    self.tried(e.to_string());
                    *self.shared.mismatch.lock().expect("mismatch lock") = None;
                    self.settled();
                }
            }
            if !self.rest(backoff).await {
                return None;
            }
            backoff = (backoff * 2).min(Duration::from_millis(500));
        }
    }

    fn offline(&mut self, cmd: Cmd) {
        match cmd {
            Cmd::Request(_, reply) => {
                let _ = reply.send(Err(ClientError::Disconnected));
            }
            Cmd::Hold { reply, .. } => {
                let _ = reply.send(Err(ClientError::Disconnected));
            }
            Cmd::Follow { target, reply } => {
                let id = self.add_follower(target);
                let _ = reply.send(Ok(id));
            }
            Cmd::Unfollow(id) => {
                self.followers.remove(&id);
            }
            Cmd::Recheck(done) => self.rechecks.push(done),
            Cmd::Reconnect | Cmd::Close => {}
        }
    }

    fn add_follower(&mut self, target: Target) -> u64 {
        self.next_follower += 1;
        self.followers.insert(self.next_follower, target);
        self.next_follower
    }

    async fn session(
        &mut self,
        stream: Connection,
        ready: &mut Option<oneshot::Sender<Result<(), ClientError>>>,
    ) -> End {
        let Connection {
            read,
            mut write,
            relay,
        } = stream;
        let (writer, mut to_write) = mpsc::unbounded_channel::<String>();
        tokio::spawn(async move {
            while let Some(mut line) = to_write.recv().await {
                line.push('\n');
                if write.write_all(line.as_bytes()).await.is_err() {
                    return;
                }
            }
        });
        let mut conn = Conn {
            lines: BufReader::new(read).lines(),
            writer,
            pending: HashMap::new(),
            next_id: 0,
            events: None,
            follows: HashMap::new(),
            lagged: false,
            lagged_follows: Vec::new(),
        };
        let allow_replace = ready.is_some();
        self.awaiting(Awaiting::Handshake);
        let shaken = match ready {
            Some(_) => tokio::time::timeout(
                self.options.startup_timeout,
                self.handshake(&mut conn, allow_replace),
            )
            .await
            .unwrap_or(Err(ClientError::Timeout)),
            None => self.handshake(&mut conn, false).await,
        };
        match shaken {
            Ok(Handshake::Ready) => {
                self.replaced = false;
            }
            Ok(Handshake::Replacing) => return End::Replacing,
            Err(e @ ClientError::Mismatch(_)) => {
                self.settled();
                if let Some(r) = ready.take() {
                    let _ = r.send(Err(e));
                    return End::Closed;
                }
                return End::Refused;
            }
            Err(ClientError::Closed) => return End::Closed,
            Err(e) => {
                if ready.is_some() {
                    let why = match (&e, relay) {
                        (ClientError::Disconnected | ClientError::Timeout, Some(relay)) => relay
                            .said()
                            .await
                            .unwrap_or_else(|| format!("through the relay: {e}")),
                        _ => e.to_string(),
                    };
                    self.tried(why);
                }
                self.settled();
                return End::Refused;
            }
        }
        self.announce(Change::Connection { connected: true });
        self.settled();
        if let Some(r) = ready.take() {
            let _ = r.send(Ok(()));
        }
        loop {
            if self.catch_up(&mut conn).await.is_err() {
                return conn.lose();
            }
            tokio::select! {
                line = conn.lines.next_line() => {
                    let Ok(Some(line)) = line else { return conn.lose() };
                    if self.on_line(&mut conn, &line).is_err() {
                        return conn.lose();
                    }
                }
                cmd = self.cmds.recv() => match cmd {
                    None | Some(Cmd::Close) => return End::Closed,
                    Some(Cmd::Reconnect) => return conn.lose(),
                    Some(Cmd::Follow { target, reply }) => {
                        let id = self.add_follower(target);
                        let subscribed = self.subscribe_follower(&mut conn, id).await;
                        if matches!(subscribed, Err(ClientError::Disconnected)) {
                            if reply.send(Ok(id)).is_err() {
                                self.followers.remove(&id);
                            }
                            return conn.lose();
                        }
                        let _ = reply.send(match subscribed {
                            Ok(()) if self.followers.contains_key(&id) => Ok(id),
                            Ok(()) => Err(ClientError::Rpc(x100_proto::RpcError::new(
                                ErrorCode::NotFound,
                                "nothing to follow there",
                            ))),
                            Err(e) => Err(e),
                        });
                    }
                    Some(Cmd::Hold { held, reply }) => {
                        let done = self.hold(&mut conn, held).await;
                        let failed = done.is_err();
                        let _ = reply.send(done);
                        if failed {
                            return conn.lose();
                        }
                    }
                    Some(cmd) => self.on_command(&mut conn, cmd),
                },
                () = std::future::ready(()), if conn.lagged || !conn.lagged_follows.is_empty() => {},
            }
        }
    }

    async fn catch_up(&mut self, conn: &mut Conn) -> Result<(), ClientError> {
        if std::mem::take(&mut conn.lagged) {
            self.subscribe_events(conn).await?;
        }
        for id in std::mem::take(&mut conn.lagged_follows) {
            self.resubscribe(conn, id).await?;
        }
        Ok(())
    }

    async fn handshake(
        &mut self,
        conn: &mut Conn,
        allow_replace: bool,
    ) -> Result<Handshake, ClientError> {
        let replace_if_idle =
            allow_replace && !self.replaced && self.options.transport.can_restart();
        let hello = Hello {
            client: self.options.name.clone(),
            protocol: PROTOCOL_VERSION,
            build: BUILD.into(),
            replace_if_idle,
        };
        let welcome = match self.rpc_value(conn, hello.into()).await {
            Err(ClientError::Rpc(e)) if e.code == ErrorCode::UnsupportedProtocol => {
                e.data.map(|d| *d).unwrap_or_default()
            }
            other => other?,
        };
        if replace_if_idle && welcome["replacing"].as_bool() == Some(true) {
            self.replaced = true;
            return Ok(Handshake::Replacing);
        }
        let mismatch = Mismatch::of_daemon(&welcome);
        *self.shared.mismatch.lock().expect("mismatch lock") = mismatch.clone();
        if let Some(m) = mismatch {
            self.announce(Change::Connection { connected: false });
            return Err(ClientError::Mismatch(m));
        }
        self.awaiting(Awaiting::Snapshot);
        self.subscribe_events(conn).await?;
        let ids: Vec<u64> = self.followers.keys().copied().collect();
        for id in ids {
            self.resubscribe(conn, id).await?;
        }
        Ok(Handshake::Ready)
    }

    async fn subscribe_events(&mut self, conn: &mut Conn) -> Result<(), ClientError> {
        let have = self.shared.have_snapshot.load(Ordering::SeqCst);
        let resume = have.then(|| self.shared.state.read().expect("state lock").cursor());
        match self.subscribe_after(conn, resume).await {
            Err(ClientError::Rpc(e)) if have && e.code == ErrorCode::Rejected => {
                self.subscribe_after(conn, None).await
            }
            other => other,
        }
    }

    async fn hold(&mut self, conn: &mut Conn, held: Held) -> Result<(), ClientError> {
        match (held, &mut self.only) {
            (_, None) => return Ok(()),
            (Held::Everything, only) => *only = None,
            (Held::Project(id), Some(only)) => {
                if !only.insert(id) {
                    return Ok(());
                }
            }
        }
        if let Some(subscription) = conn.events.take() {
            let (tx, _) = oneshot::channel();
            conn.send(x100_proto::Unsubscribe { subscription }.into(), tx);
        }
        match self.only {
            None => self.subscribe_after(conn, None).await,
            Some(_) => self.subscribe_events(conn).await,
        }
    }

    async fn subscribe_after(
        &mut self,
        conn: &mut Conn,
        resume: Option<Cursor>,
    ) -> Result<(), ClientError> {
        let only = self.only.clone();
        let answer = self.rpc(conn, Subscribe { resume, only }).await?;
        let Subscribed {
            subscription,
            snapshot,
            added,
        } = answer;
        conn.events = Some(subscription);
        if let Some(snapshot) = snapshot {
            *self.shared.state.write().expect("state lock") = snapshot;
            self.shared.have_snapshot.store(true, Ordering::SeqCst);
            self.shared
                .awaiting
                .store(Awaiting::code(None), Ordering::SeqCst);
            *self.shared.last_error.lock().expect("last error lock") = None;
            self.announce(Change::Reset);
        }
        if !added.is_empty() {
            let mut state = self.shared.state.write().expect("state lock");
            state.projects.extend(added);
            drop(state);
            self.announce(Change::Reset);
        }
        Ok(())
    }

    async fn resubscribe(&mut self, conn: &mut Conn, id: u64) -> Result<(), ClientError> {
        match self.subscribe_follower(conn, id).await {
            Err(ClientError::Rpc(_)) => Ok(()),
            other => other,
        }
    }

    async fn subscribe_follower(&mut self, conn: &mut Conn, id: u64) -> Result<(), ClientError> {
        conn.follows.retain(|_, local| *local != id);
        let subscribed = match self.followers.get(&id) {
            None => return Ok(()),
            Some(Target::Thread {
                project,
                thread,
                last,
                open_lead_rows,
                ..
            }) => {
                let request = SubscribeThread {
                    project: *project,
                    thread: thread.clone(),
                    after: *last,
                    refresh: open_lead_rows.iter().flatten().copied().collect(),
                };
                self.rpc(conn, request)
                    .await
                    .map(|done| (done.subscription, done.refreshed))
            }
            Some(Target::Terminal {
                project,
                lease,
                last,
                ..
            }) => {
                let request = SubscribeTerminal {
                    project: *project,
                    run: lease.run,
                    generation: Some(lease.generation),
                    after: *last,
                };
                self.rpc(conn, request)
                    .await
                    .map(|done| (done.subscription, Vec::new()))
            }
        };
        match subscribed {
            Ok((subscription, refreshed)) => {
                conn.follows.insert(subscription, id);
                self.thread_rows(id, refreshed);
                Ok(())
            }
            Err(ClientError::Rpc(e)) if e.code == ErrorCode::NotFound => {
                self.followers.remove(&id);
                Ok(())
            }
            Err(ClientError::Rpc(e)) => {
                self.followers.remove(&id);
                Err(ClientError::Rpc(e))
            }
            Err(e) => Err(e),
        }
    }

    fn thread_rows(&mut self, id: u64, rows: Vec<ThreadItem>) {
        let Some(Target::Thread {
            last,
            open_lead_rows,
            items,
            ..
        }) = self.followers.get_mut(&id)
        else {
            return;
        };
        for row in rows {
            *last = Some(last.map_or(row.position, |prev| prev.max(row.position)));
            if let Some(open) = open_lead_rows {
                if row.streaming {
                    open.insert(row.position);
                } else {
                    open.remove(&row.position);
                }
            }
            let _ = items.send((*last, row));
        }
    }

    async fn rpc<M: Method + Into<Call>>(
        &mut self,
        conn: &mut Conn,
        params: M,
    ) -> Result<M::Result, ClientError> {
        let value = self.rpc_value(conn, params.into()).await?;
        serde_json::from_value(value)
            .map_err(|e| ClientError::Protocol(format!("a malformed result of {}: {e}", M::NAME)))
    }

    async fn rpc_value(&mut self, conn: &mut Conn, call: Call) -> Result<Value, ClientError> {
        let (tx, mut rx) = oneshot::channel();
        conn.send(call, tx);
        let value = loop {
            tokio::select! {
                biased;
                answer = &mut rx => break answer.map_err(|_| ClientError::Disconnected)??,
                line = conn.lines.next_line() => match line {
                    Ok(Some(line)) => self.on_line(conn, &line)?,
                    _ => return Err(ClientError::Disconnected),
                },
            }
        };
        Ok(value)
    }

    fn on_command(&mut self, conn: &mut Conn, cmd: Cmd) {
        match cmd {
            Cmd::Request(call, reply) => conn.send(*call, reply),
            Cmd::Follow { .. } | Cmd::Hold { .. } => unreachable!("the session loop follows"),
            Cmd::Recheck(done) => {
                let _ = done.send(());
            }
            Cmd::Unfollow(id) => {
                self.followers.remove(&id);
                if let Some((sub, _)) = conn.follows.iter().find(|(_, l)| **l == id) {
                    let sub = *sub;
                    conn.follows.remove(&sub);
                    let (tx, _) = oneshot::channel();
                    conn.send(x100_proto::Unsubscribe { subscription: sub }.into(), tx);
                }
            }
            Cmd::Reconnect | Cmd::Close => {}
        }
    }

    fn on_line(&mut self, conn: &mut Conn, line: &str) -> Result<(), ClientError> {
        match Message::parse(line) {
            Ok(Message::Response(Response {
                id: Some(Id::Number(id)),
                outcome,
            })) => {
                if let Some(reply) = conn.pending.remove(&id) {
                    let _ = reply.send(outcome.map_err(ClientError::Rpc));
                }
            }
            Ok(Message::Notice(notice)) => return self.on_notice(conn, notice),
            Err(_) | Ok(_) => return Err(self.resync()),
        }
        Ok(())
    }

    fn resync(&self) -> ClientError {
        self.shared.have_snapshot.store(false, Ordering::SeqCst);
        ClientError::Disconnected
    }

    fn on_notice(&mut self, conn: &mut Conn, notice: Notice) -> Result<(), ClientError> {
        match notice {
            Notice::Event(event) => {
                let (sub, change) = {
                    let mut state = self.shared.state.write().expect("state lock");
                    match event {
                        EventNotice::Daemon {
                            subscription,
                            envelope,
                        } => {
                            if Some(subscription) != conn.events {
                                return Ok(());
                            }
                            let applied = state.daemon.apply(&envelope);
                            if applied.is_ok()
                                && let x100_core::event::DaemonEvent::ProjectDeleted { project } =
                                    envelope.event
                            {
                                state.projects.remove(&project);
                            }
                            (subscription, applied.map(Change::Daemon))
                        }
                        EventNotice::Project {
                            subscription,
                            project,
                            envelope,
                        } => {
                            if Some(subscription) != conn.events {
                                return Ok(());
                            }
                            let fresh = !state.projects.contains_key(&project);
                            let result =
                                state.projects.entry(project).or_default().apply(&envelope);
                            if result.is_err() && fresh {
                                state.projects.remove(&project);
                            }
                            (
                                subscription,
                                result.map(|changes| Change::Project { project, changes }),
                            )
                        }
                    }
                };
                let _ = sub;
                match change {
                    Ok(change) => self.announce(change),
                    Err(_) => return Err(self.resync()),
                }
            }
            Notice::ThreadRows(t) => {
                if let Some(&id) = conn.follows.get(&t.subscription) {
                    self.thread_rows(id, t.rows);
                }
            }
            Notice::TerminalChunk(t) => {
                let local = conn.follows.get(&t.subscription);
                if let Some(Target::Terminal { last, items, .. }) =
                    local.and_then(|l| self.followers.get_mut(l))
                    && last.is_none_or(|last| t.position > last)
                {
                    *last = Some(t.position);
                    let _ = items.send((t.position, t.chunk));
                }
            }
            Notice::Closed(closed) => {
                if Some(closed.subscription) == conn.events {
                    conn.events = None;
                    match closed.because {
                        ClosedBecause::Lagged => conn.lagged = true,
                        ClosedBecause::Shutdown => return Err(ClientError::Disconnected),
                    }
                } else if let Some(local) = conn.follows.remove(&closed.subscription) {
                    match closed.because {
                        ClosedBecause::Lagged => conn.lagged_follows.push(local),
                        ClosedBecause::Shutdown => return Err(ClientError::Disconnected),
                    }
                }
            }
        }
        Ok(())
    }
}

impl Conn {
    fn send(&mut self, call: Call, reply: Reply) {
        self.next_id += 1;
        let id = self.next_id;
        let line = Message::Request(Request {
            id: Id::Number(id),
            call,
        })
        .to_line();
        self.pending.insert(id, reply);
        let _ = self.writer.send(line);
    }

    fn lose(&mut self) -> End {
        for (_, reply) in self.pending.drain() {
            let _ = reply.send(Err(ClientError::Disconnected));
        }
        End::Lost
    }
}

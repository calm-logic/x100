//! The task that owns the connection: connects, takes the snapshot, applies the stream, answers
//! requests, and starts again from the cursors when the connection drops.

use std::collections::HashMap;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use serde_json::Value;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, Lines};
use tokio::sync::{mpsc, oneshot};
use x100_core::thread::Origin;
use x100_proto::{
    BUILD, Call, ClosedBecause, ErrorCode, EventNotice, Hello, Id, Message, Method, Mismatch,
    Notice, PROTOCOL_VERSION, Request, Response, Subscribe, SubscribeTerminal, SubscribeThread,
    SubscribeTranscript, Subscribed, SubscriptionId,
};

use crate::transport::{Connection, Reader};
use crate::{Awaiting, Change, ClientError, Cmd, Options, Shared, Target};

type Reply = oneshot::Sender<Result<Value, ClientError>>;

struct Manager {
    options: Options,
    shared: std::sync::Arc<Shared>,
    cmds: mpsc::UnboundedReceiver<Cmd>,
    followers: HashMap<u64, Target>,
    next_follower: u64,
    /// Guards against an infinite replace loop if the replacement daemon is still mismatched.
    replaced: bool,
}

/// One connection.
struct Conn {
    lines: Lines<BufReader<Reader>>,
    writer: mpsc::UnboundedSender<String>,
    pending: HashMap<u64, Reply>,
    next_id: u64,
    events: Option<SubscriptionId>,
    /// Which follower each transcript or terminal subscription feeds.
    follows: HashMap<SubscriptionId, u64>,
    /// An event could not be applied: the state is wrong and a new snapshot must replace it.
    resync: bool,
    /// The daemon ended the event subscription because this client read too slowly.
    lagged: bool,
    /// The daemon is stopping.
    shutdown: bool,
    lagged_follows: Vec<u64>,
}

enum End {
    Closed,
    Lost,
    /// The connection opened but the daemon never said welcome.
    Refused,
    /// The idle old daemon is shutting down so this client can reconnect and start the new one.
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
        options,
        shared,
        cmds,
        followers: HashMap::new(),
        next_follower: 0,
        replaced: false,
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
            // A relay that starts and at once gives up would otherwise be started again and again.
            End::Refused => pause = (pause * 2).min(Duration::from_secs(2)),
            End::Replacing => pause = Duration::from_millis(100),
        }
        tokio::time::sleep(pause).await;
    }
}

impl Manager {
    fn announce(&self, change: Change) {
        if let Change::Connection { connected } = change {
            self.shared.connected.store(connected, Ordering::SeqCst);
        }
        let _ = self.shared.changes.send(change);
    }

    /// The step the first snapshot waits on, while none is held.
    fn awaiting(&self, step: Awaiting) {
        if !self.shared.have_snapshot.load(Ordering::SeqCst) {
            self.shared
                .awaiting
                .store(Awaiting::code(Some(step)), Ordering::SeqCst);
        }
    }

    /// Why a try before the first snapshot failed. The client tries again; an interface may say
    /// it while it waits, and [`crate::Client::connect`] gives it when it gives up.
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
                    // Nothing answering is no reason to stop: the daemon may be starting, or
                    // the relay's machine waking. `Client::connect` has a limit of its own.
                    self.tried(e.to_string());
                }
            }
            let nap = tokio::time::sleep(backoff);
            tokio::pin!(nap);
            loop {
                tokio::select! {
                    () = &mut nap => break,
                    cmd = self.cmds.recv() => match cmd {
                        None | Some(Cmd::Close) => return None,
                        Some(cmd) => self.offline(cmd),
                    },
                }
            }
            backoff = (backoff * 2).min(Duration::from_millis(500));
        }
    }

    /// A command while there is no connection. Following is remembered and starts when the
    /// connection does; a request is refused at once rather than left to wait.
    fn offline(&mut self, cmd: Cmd) {
        match cmd {
            Cmd::Request(_, reply) => {
                let _ = reply.send(Err(ClientError::Disconnected));
            }
            Cmd::Follow { target, reply } => {
                let id = self.add_follower(target);
                let _ = reply.send(Ok(id));
            }
            Cmd::Unfollow(id) => {
                self.followers.remove(&id);
            }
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
        // Writing has a task of its own: if the daemon is writing to us while we are writing to
        // it, neither side may wait for the other to read.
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
            resync: false,
            lagged: false,
            shutdown: false,
            lagged_follows: Vec::new(),
        };
        let allow_replace = ready.is_some();
        self.awaiting(Awaiting::Handshake);
        let shaken = match ready {
            // A first handshake is bounded, so a relay that never answers is dropped and started
            // again rather than waited on forever.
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
            // Another build: trying again gives the same answer, so the first connection ends
            // here and says why. Later, the client keeps trying, for a daemon replaced again.
            Err(e @ ClientError::Mismatch(_)) => {
                if let Some(r) = ready.take() {
                    let _ = r.send(Err(e));
                    return End::Closed;
                }
                return End::Refused;
            }
            Err(ClientError::Closed) => return End::Closed,
            // A relay that stopped, a daemon that went away or did not answer in time: tried
            // again with the backoff, before the first snapshot as after it.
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
                return End::Refused;
            }
        }
        // Connected before ready: a client that has just connected is never read as stale.
        self.announce(Change::Connection { connected: true });
        if let Some(r) = ready.take() {
            let _ = r.send(Ok(()));
        }
        loop {
            tokio::select! {
                line = conn.lines.next_line() => match line {
                    Ok(Some(line)) => self.on_line(&mut conn, &line),
                    _ => return conn.lose(),
                },
                cmd = self.cmds.recv() => match cmd {
                    None | Some(Cmd::Close) => return End::Closed,
                    Some(Cmd::Reconnect) => return conn.lose(),
                    Some(Cmd::Follow { target, reply }) => {
                        let id = self.add_follower(target);
                        let subscribed = self.subscribe_follower(&mut conn, id).await;
                        let _ = reply.send(match subscribed {
                            Ok(()) if self.followers.contains_key(&id) => Ok(id),
                            Ok(()) => Err(ClientError::Rpc(x100_proto::RpcError::new(
                                ErrorCode::NotFound,
                                "nothing to follow there",
                            ))),
                            Err(e) => Err(e),
                        });
                    }
                    Some(cmd) => self.on_command(&mut conn, cmd),
                },
            }
            if conn.shutdown {
                return conn.lose();
            }
            if conn.resync {
                // Nothing already held can be trusted: start from a snapshot.
                self.shared.have_snapshot.store(false, Ordering::SeqCst);
                return conn.lose();
            }
            if let Err(e) = self.catch_up(&mut conn).await {
                if matches!(e, ClientError::Closed) {
                    return End::Closed;
                }
                return conn.lose();
            }
        }
    }

    /// Subscribes again where a subscription was cut off for lagging.
    async fn catch_up(&mut self, conn: &mut Conn) -> Result<(), ClientError> {
        if conn.lagged {
            conn.lagged = false;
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
        // Read as any build's welcome first: one from another build may not fit this build's.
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

    /// Resumes from the cursors if a snapshot is held, and takes a snapshot if not, or if the
    /// daemon says the cursors are not its own.
    async fn subscribe_events(&mut self, conn: &mut Conn) -> Result<(), ClientError> {
        let have = self.shared.have_snapshot.load(Ordering::SeqCst);
        let resume = have.then(|| self.shared.state.read().expect("state lock").cursor());
        let answer = match self.rpc(conn, Subscribe { resume }).await {
            Err(ClientError::Rpc(e)) if have && e.code == ErrorCode::Rejected => {
                self.rpc(conn, Subscribe { resume: None }).await?
            }
            other => other?,
        };
        let Subscribed {
            subscription,
            snapshot,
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
        Ok(())
    }

    /// Follows again after a reconnect or a lag. A refusal has already ended that stream, and
    /// is no reason to drop the connection.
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
            Some(Target::Transcript {
                project,
                agent,
                last,
                ..
            }) => {
                let request = SubscribeTranscript {
                    project: *project,
                    agent: *agent,
                    after: *last,
                };
                self.rpc(conn, request).await.map(|done| done.subscription)
            }
            Some(Target::Thread {
                project,
                thread,
                last,
                ..
            }) => {
                let request = SubscribeThread {
                    project: *project,
                    thread: thread.clone(),
                    after: *last,
                };
                self.rpc(conn, request).await.map(|done| done.subscription)
            }
            Some(Target::Terminal {
                project,
                driver,
                last,
                ..
            }) => {
                let request = SubscribeTerminal {
                    project: *project,
                    driver: *driver,
                    after: *last,
                };
                self.rpc(conn, request).await.map(|done| done.subscription)
            }
        };
        match subscribed {
            Ok(subscription) => {
                conn.follows.insert(subscription, id);
                Ok(())
            }
            // The agent or the terminal is gone, so nothing will come: end its stream.
            Err(ClientError::Rpc(e)) if e.code == ErrorCode::NotFound => {
                self.followers.remove(&id);
                Ok(())
            }
            // Refused for another reason, such as a daemon that cannot serve it yet: the stream
            // ends too, and the caller of a new follow is told why.
            Err(ClientError::Rpc(e)) => {
                self.followers.remove(&id);
                Err(ClientError::Rpc(e))
            }
            Err(e) => Err(e),
        }
    }

    /// A request made during the handshake: sent, then lines are read and applied until its
    /// answer comes.
    async fn rpc<M: Method + Into<Call>>(
        &mut self,
        conn: &mut Conn,
        params: M,
    ) -> Result<M::Result, ClientError> {
        let value = self.rpc_value(conn, params.into()).await?;
        serde_json::from_value(value)
            .map_err(|e| ClientError::Protocol(format!("a malformed result of {}: {e}", M::NAME)))
    }

    /// The answer as sent, for a caller that must read it before it is read as this build's type.
    async fn rpc_value(&mut self, conn: &mut Conn, call: Call) -> Result<Value, ClientError> {
        let (tx, mut rx) = oneshot::channel();
        conn.send(call, tx);
        let value = loop {
            // The answer first: notices for a subscription follow its result closely, and must not
            // be read before the caller has recorded the subscription they belong to.
            tokio::select! {
                biased;
                answer = &mut rx => break answer.map_err(|_| ClientError::Disconnected)??,
                line = conn.lines.next_line() => match line {
                    Ok(Some(line)) => self.on_line(conn, &line),
                    _ => return Err(ClientError::Disconnected),
                },
            }
        };
        Ok(value)
    }

    fn on_command(&mut self, conn: &mut Conn, cmd: Cmd) {
        match cmd {
            Cmd::Request(call, reply) => conn.send(*call, reply),
            Cmd::Follow { .. } => unreachable!("the session loop follows"),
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

    fn on_line(&mut self, conn: &mut Conn, line: &str) {
        match Message::parse(line) {
            Ok(Message::Response(Response {
                id: Some(Id::Number(id)),
                outcome,
            })) => {
                if let Some(reply) = conn.pending.remove(&id) {
                    let _ = reply.send(outcome.map_err(ClientError::Rpc));
                }
            }
            Ok(Message::Notice(notice)) => self.on_notice(conn, notice),
            // A line this client cannot read is a daemon it cannot trust.
            Err(_) | Ok(_) => conn.resync = true,
        }
    }

    fn on_notice(&mut self, conn: &mut Conn, notice: Notice) {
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
                                return;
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
                                return;
                            }
                            // A project opened since the snapshot starts empty and is told its
                            // first event.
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
                    // An event missed or repeated: the state is no longer the daemon's.
                    Err(_) => conn.resync = true,
                }
            }
            Notice::TranscriptEntry(t) => {
                let local = conn.follows.get(&t.subscription);
                if let Some(Target::Transcript { last, items, .. }) =
                    local.and_then(|l| self.followers.get_mut(l))
                    && last.is_none_or(|last| t.position > last)
                {
                    *last = Some(t.position);
                    let _ = items.send((t.position, t.entry));
                }
            }
            Notice::ThreadRows(t) => {
                let local = conn.follows.get(&t.subscription);
                if let Some(Target::Thread { last, items, .. }) =
                    local.and_then(|l| self.followers.get_mut(l))
                {
                    // Each source is in its own order, so a row at or before what has been handed
                    // on is one that was sent again after a reconnect.
                    for row in t.rows {
                        let fresh = match row.origin {
                            Origin::Transcript { pos } => {
                                last.transcript.is_none_or(|seen| pos > seen)
                            }
                            Origin::Event { seq } => last.events.is_none_or(|seen| seq > seen),
                        };
                        if !fresh {
                            continue;
                        }
                        match row.origin {
                            Origin::Transcript { pos } => last.transcript = Some(pos),
                            Origin::Event { seq } => last.events = Some(seq),
                        }
                        let _ = items.send((*last, row));
                    }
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
                        ClosedBecause::Shutdown => conn.shutdown = true,
                    }
                } else if let Some(local) = conn.follows.remove(&closed.subscription) {
                    match closed.because {
                        ClosedBecause::Lagged => conn.lagged_follows.push(local),
                        ClosedBecause::Shutdown => conn.shutdown = true,
                    }
                }
            }
        }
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

    /// The connection is over: whoever waits for an answer is told so.
    fn lose(&mut self) -> End {
        for (_, reply) in self.pending.drain() {
            let _ = reply.send(Err(ClientError::Disconnected));
        }
        End::Lost
    }
}

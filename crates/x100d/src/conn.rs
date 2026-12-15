use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::Value;
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::UnixStream;
use tokio::net::unix::OwnedWriteHalf;
use tokio::sync::{OwnedSemaphorePermit, Semaphore, mpsc, watch};
use tokio::task::{AbortHandle, JoinHandle, JoinSet};
use x100_proto::{
    BadLine, Call, ClosedBecause, ErrorCode, EventNotice, Hello, Message, Method, Notice, Request,
    Response, RpcError, Subscribe, SubscribeTerminal, SubscribeThread, Subscribed,
    SubscriptionClosed, SubscriptionId, TerminalNotice, TerminalSubscribed, ThreadNotice,
    ThreadSubscribed, Unsubscribe, handshake,
};

use crate::hub::{Hub, NewProject, Registered};
use crate::methods::{self, blocking, store_error};

const RESERVE: usize = 16;

type Active = Arc<Mutex<HashSet<SubscriptionId>>>;

struct Queued {
    message: Message,
    _permit: Option<OwnedSemaphorePermit>,
    gates: Vec<watch::Sender<bool>>,
}

#[derive(Clone)]
struct Outbox {
    writer: AbortHandle,
    queue: mpsc::Sender<Queued>,
    permits: Arc<Semaphore>,
    lag_after: Duration,
}

impl Outbox {
    async fn response(
        &self,
        response: Response,
        gates: Vec<watch::Sender<bool>>,
    ) -> Result<(), ()> {
        let message = Message::Response(response);
        self.queue
            .send(Queued {
                message,
                _permit: None,
                gates,
            })
            .await
            .map_err(drop)
    }

    async fn notify(&self, notice: Notice) -> Result<(), ()> {
        tokio::time::timeout(self.lag_after, async {
            let permit = Arc::clone(&self.permits)
                .acquire_owned()
                .await
                .map_err(drop)?;
            self.queue
                .send(Queued {
                    message: Message::Notice(notice),
                    _permit: Some(permit),
                    gates: Vec::new(),
                })
                .await
                .map_err(drop)
        })
        .await
        .map_err(drop)?
    }

    fn urgent(&self, notice: Notice) {
        let queued = Queued {
            message: Message::Notice(notice),
            _permit: None,
            gates: Vec::new(),
        };
        if self.queue.try_send(queued).is_err() {
            self.writer.abort();
        }
    }
}

struct Conn {
    hub: Arc<Hub>,
    out: Outbox,
    active: Active,
    subs: HashMap<SubscriptionId, JoinHandle<()>>,
    gates: Vec<watch::Sender<bool>>,
    next_sub: u64,
    said_hello: bool,
    other_build: bool,
    replace_shutdown: bool,
    events: Option<SubscriptionId>,
}

pub(crate) async fn serve(hub: Arc<Hub>, stream: UnixStream, shutdown: watch::Receiver<bool>) {
    let _conn_guard = hub.track_connection();
    let hub_stop = Arc::clone(&hub);
    let (read, write) = stream.into_split();
    let (queue_tx, queue) = mpsc::channel(hub.config.queue_capacity + RESERVE);
    let active: Active = Arc::default();
    let mut writer = JoinSet::new();
    let task = writer.spawn(write_loop(write, queue, Arc::clone(&active)));
    let out = Outbox {
        writer: task,
        queue: queue_tx,
        permits: Arc::new(Semaphore::new(hub.config.queue_capacity)),
        lag_after: hub.config.lag_after,
    };
    let mut conn = Conn {
        hub,
        out,
        active,
        subs: HashMap::new(),
        gates: Vec::new(),
        next_sub: 0,
        said_hello: false,
        other_build: false,
        replace_shutdown: false,
        events: None,
    };
    let mut reader = BufReader::new(read);
    let end = conn.read_requests(&mut reader, shutdown).await;
    let reader = (end == End::TooLong).then_some(reader);
    conn.abort_subscriptions();
    if end == End::WriteStopped {
        writer.abort_all();
    }
    let subs = std::mem::take(&mut conn.subs);
    let replace_shutdown = conn.replace_shutdown;
    drop(conn);
    for (_, task) in subs {
        let _ = task.await;
    }
    if end != End::WriteStopped {
        let _ = tokio::time::timeout(Duration::from_secs(2), writer.join_next()).await;
    }
    writer.shutdown().await;
    if replace_shutdown {
        hub_stop.request_stop();
    }
    if let Some(mut reader) = reader {
        let _ = tokio::time::timeout(
            Duration::from_secs(1),
            tokio::io::copy(&mut reader, &mut tokio::io::sink()),
        )
        .await;
    }
}

#[derive(PartialEq, Eq)]
enum End {
    Drain,
    TooLong,
    WriteStopped,
}

enum Read {
    Line,
    Eof,
    TooLong,
}

async fn read_line<R: AsyncBufRead + Unpin>(
    r: &mut R,
    buf: &mut Vec<u8>,
    max: usize,
) -> std::io::Result<Read> {
    buf.clear();
    loop {
        let chunk = r.fill_buf().await?;
        if chunk.is_empty() {
            return Ok(Read::Eof);
        }
        let end = chunk.iter().position(|b| *b == b'\n');
        let take = end.unwrap_or(chunk.len());
        if buf.len() + take > max {
            return Ok(Read::TooLong);
        }
        buf.extend_from_slice(&chunk[..take]);
        r.consume(take + usize::from(end.is_some()));
        if end.is_some() {
            return Ok(Read::Line);
        }
    }
}

async fn write_loop(mut write: OwnedWriteHalf, mut queue: mpsc::Receiver<Queued>, active: Active) {
    while let Some(Queued {
        message,
        _permit,
        gates,
    }) = queue.recv().await
    {
        if let Message::Notice(
            Notice::Event(EventNotice::Daemon { subscription, .. })
            | Notice::Event(EventNotice::Project { subscription, .. })
            | Notice::ThreadRows(ThreadNotice { subscription, .. })
            | Notice::TerminalChunk(TerminalNotice { subscription, .. }),
        ) = &message
            && !active.lock().expect("active lock").contains(subscription)
        {
            continue;
        }
        let mut line = message.to_line();
        line.push('\n');
        if write.write_all(line.as_bytes()).await.is_err() {
            return;
        }
        for gate in gates {
            let _ = gate.send(true);
        }
    }
    let _ = write.shutdown().await;
}

impl Conn {
    async fn read_requests(
        &mut self,
        reader: &mut (impl AsyncBufRead + Unpin),
        mut shutdown: watch::Receiver<bool>,
    ) -> End {
        let max_line = self.hub.config.max_line;
        let mut buf = Vec::new();
        loop {
            let line = tokio::select! {
                biased;
                _ = shutdown.changed() => {
                    self.close_all(ClosedBecause::Shutdown);
                    return End::Drain;
                }
                () = self.out.queue.closed() => return End::WriteStopped,
                line = read_line(reader, &mut buf, max_line) => line,
            };
            match line {
                Ok(Read::Line) => {
                    if self.handle(&buf).await.is_err() {
                        return End::WriteStopped;
                    }
                    if self.other_build {
                        return End::Drain;
                    }
                }
                Ok(Read::TooLong) => {
                    let error = RpcError::new(
                        ErrorCode::TooLarge,
                        format!("a line is at most {max_line} bytes"),
                    );
                    return match self.respond(Response::err(None, error)).await {
                        Ok(()) => End::TooLong,
                        Err(()) => End::WriteStopped,
                    };
                }
                Ok(Read::Eof) | Err(_) => return End::Drain,
            }
        }
    }

    async fn respond(&mut self, response: Response) -> Result<(), ()> {
        let gates = std::mem::take(&mut self.gates);
        let Some(mut written) = gates.first().map(watch::Sender::subscribe) else {
            return self.out.response(response, gates).await;
        };
        tokio::time::timeout(self.hub.config.subscribe_response_timeout, async {
            self.out.response(response, gates).await?;
            written.wait_for(|open| *open).await.map_err(drop)?;
            Ok(())
        })
        .await
        .map_err(drop)?
    }

    async fn handle(&mut self, line: &[u8]) -> Result<(), ()> {
        let parsed = match std::str::from_utf8(line) {
            Ok(text) => match self.refuse_other_build(text) {
                Some(refused) => Err(refused),
                None => Message::parse(text),
            },
            Err(e) => Err(BadLine {
                id: None,
                error: RpcError::new(ErrorCode::ParseError, e.to_string()),
            }),
        };
        let response = match parsed {
            Ok(Message::Request(Request { id, call })) => {
                let outcome = self.request(call).await;
                Response {
                    id: Some(id),
                    outcome,
                }
            }
            Err(BadLine { id, error }) => Response::err(id, error),
            Ok(_) => Response::err(
                None,
                RpcError::new(ErrorCode::InvalidRequest, "a client sends requests only"),
            ),
        };
        self.respond(response).await
    }

    async fn request(&mut self, call: Call) -> Result<Value, RpcError> {
        if !self.said_hello {
            return match call {
                Call::Hello(h) => self.hello(h),
                _ => Err(RpcError::new(
                    ErrorCode::InvalidRequest,
                    "the first request must be hello",
                )),
            };
        }
        match call {
            Call::Hello(_) => Err(RpcError::new(
                ErrorCode::InvalidRequest,
                "hello was said already",
            )),
            Call::Subscribe(p) => self.subscribe(p).await,
            Call::Unsubscribe(p) => self.unsubscribe(p),
            Call::SubscribeThread(p) => self.subscribe_thread(p).await,
            Call::SubscribeTerminal(p) => self.subscribe_terminal(p).await,
            other => methods::call(&self.hub, other).await,
        }
    }

    fn refuse_other_build(&mut self, line: &str) -> Option<BadLine> {
        if self.said_hello {
            return None;
        }
        let v: Value = serde_json::from_str(line).ok()?;
        if v["method"] != Hello::NAME {
            return None;
        }
        let params = &v["params"];
        handshake::check_hello(params).err()?;
        let replace_if_idle = params["replace_if_idle"].as_bool().unwrap_or(false);
        let (replacing, busy) = if replace_if_idle {
            match self.hub.busy_reason() {
                None => (true, None),
                Some(why) => (false, Some(why)),
            }
        } else {
            (false, None)
        };
        let error = handshake::check_hello_with(params, replacing, busy).unwrap_err();
        self.other_build = true;
        self.replace_shutdown = replacing;
        let id = serde_json::from_value(v["id"].clone()).ok();
        Some(BadLine { id, error })
    }

    fn hello(&mut self, hello: Hello) -> Result<Value, RpcError> {
        if hello.replace_if_idle && self.hub.is_stale_binary() && self.hub.busy_reason().is_none() {
            self.other_build = true;
            self.replace_shutdown = true;
            return Ok(
                serde_json::to_value(handshake::welcome_replacing()).expect("results serialise")
            );
        }
        self.said_hello = true;
        Ok(serde_json::to_value(handshake::welcome()).expect("results serialise"))
    }

    fn new_subscription(&mut self) -> (SubscriptionId, watch::Receiver<bool>) {
        self.next_sub += 1;
        let id = SubscriptionId(self.next_sub);
        self.active.lock().expect("active lock").insert(id);
        let (gate, open) = watch::channel(false);
        self.gates.push(gate);
        (id, open)
    }

    async fn subscribe(&mut self, p: Subscribe) -> Result<Value, RpcError> {
        if let Some(old) = self.events {
            if self.active.lock().expect("active lock").contains(&old) {
                return Err(RpcError::new(
                    ErrorCode::Rejected,
                    "this connection follows the logs already; unsubscribe first",
                ));
            }
            if let Some(task) = self.subs.remove(&old) {
                task.abort();
            }
        }
        let hub = Arc::clone(&self.hub);
        let mut registered = blocking(move || hub.register(p.resume)).await?;
        let snapshot = registered.snapshot.take();
        let (id, gate) = self.new_subscription();
        self.events = Some(id);
        let task = tokio::spawn(follow_logs(
            registered,
            id,
            gate,
            self.out.clone(),
            Arc::clone(&self.active),
        ));
        self.subs.insert(id, task);
        Ok(serde_json::to_value(Subscribed {
            subscription: id,
            snapshot,
        })
        .expect("results serialise"))
    }

    fn unsubscribe(&mut self, p: Unsubscribe) -> Result<Value, RpcError> {
        let task = self.subs.remove(&p.subscription).ok_or_else(|| {
            RpcError::new(
                ErrorCode::UnknownSubscription,
                "no such subscription on this connection",
            )
        })?;
        task.abort();
        self.active
            .lock()
            .expect("active lock")
            .remove(&p.subscription);
        if self.events == Some(p.subscription) {
            self.events = None;
        }
        Ok(serde_json::json!({}))
    }

    async fn subscribe_thread(&mut self, p: SubscribeThread) -> Result<Value, RpcError> {
        let store = methods::project(&self.hub, p.project)?;
        let (address, after) = (p.thread.clone(), p.after);
        let first = {
            let (store, address) = (store.clone(), address.clone());
            blocking(move || crate::threads::address_info(&store, &address)).await?
        };
        let thread = address.thread_name();
        let (refreshed, items) =
            blocking(move || store.threads.follow_thread(&thread, after, &p.refresh))
                .await
                .map_err(|e| store_error(&e))?;
        let (id, gate) = self.new_subscription();
        let (out, active) = (self.out.clone(), Arc::clone(&self.active));
        let mut cursor = after;
        let task = tokio::spawn(forward(
            items,
            gate,
            id,
            out,
            active,
            move |first, items| {
                let mut rows = vec![first];
                while rows.len() < crate::threads::MOST_ROWS as usize {
                    let Ok(next) = items.try_recv() else { break };
                    rows.push(next);
                }
                cursor = cursor
                    .into_iter()
                    .chain(rows.iter().map(|row| row.position))
                    .max();
                Notice::ThreadRows(ThreadNotice {
                    subscription: id,
                    rows,
                    cursor,
                })
            },
        ));
        self.subs.insert(id, task);
        Ok(serde_json::to_value(ThreadSubscribed {
            subscription: id,
            info: first,
            refreshed,
        })
        .expect("results serialise"))
    }

    async fn subscribe_terminal(&mut self, p: SubscribeTerminal) -> Result<Value, RpcError> {
        let (store, lease) = methods::terminal_of(&self.hub, p.project, p.run, p.generation)?;
        let after = p.after;
        let chunks = blocking(move || store.terminals.follow(lease, after))
            .await
            .map_err(|e| store_error(&e))?;
        let (id, gate) = self.new_subscription();
        let (out, active) = (self.out.clone(), Arc::clone(&self.active));
        let task = tokio::spawn(forward(
            chunks,
            gate,
            id,
            out,
            active,
            move |(position, chunk), _| {
                Notice::TerminalChunk(TerminalNotice {
                    subscription: id,
                    position,
                    chunk,
                })
            },
        ));
        self.subs.insert(id, task);
        Ok(
            serde_json::to_value(TerminalSubscribed { subscription: id })
                .expect("results serialise"),
        )
    }

    fn close_all(&mut self, because: ClosedBecause) {
        let ids: Vec<_> = self.active.lock().expect("active lock").drain().collect();
        for subscription in ids {
            let notice = Notice::Closed(SubscriptionClosed {
                subscription,
                because,
            });
            self.out.urgent(notice);
        }
    }

    fn abort_subscriptions(&self) {
        for task in self.subs.values() {
            task.abort();
        }
    }
}

impl Drop for Conn {
    fn drop(&mut self) {
        self.abort_subscriptions();
    }
}

async fn follow_logs(
    registered: Registered,
    sub: SubscriptionId,
    mut gate: watch::Receiver<bool>,
    out: Outbox,
    active: Active,
) {
    if gate.wait_for(|open| *open).await.is_err() {
        return;
    }
    let Registered {
        daemon,
        projects,
        mut new_projects,
        ..
    } = registered;
    let mut tasks = JoinSet::new();
    let ctx = |gate: &watch::Receiver<bool>| (gate.clone(), out.clone(), Arc::clone(&active));
    let (g, o, a) = ctx(&gate);
    tasks.spawn(forward(daemon, g, sub, o, a, move |envelope, _| {
        Notice::Event(EventNotice::Daemon {
            subscription: sub,
            envelope,
        })
    }));
    for (project, rx) in projects {
        let (g, o, a) = ctx(&gate);
        tasks.spawn(forward(rx, g, sub, o, a, move |envelope, _| {
            Notice::Event(EventNotice::Project {
                subscription: sub,
                project,
                envelope,
            })
        }));
    }
    while let Some(NewProject { id: project, store }) = new_projects.recv().await {
        let Ok(rx) = blocking(move || store.log.follow_after(None)).await else {
            continue;
        };
        let (g, o, a) = ctx(&gate);
        tasks.spawn(forward(rx, g, sub, o, a, move |envelope, _| {
            Notice::Event(EventNotice::Project {
                subscription: sub,
                project,
                envelope,
            })
        }));
    }
}

async fn forward<T>(
    mut rx: mpsc::UnboundedReceiver<T>,
    mut gate: watch::Receiver<bool>,
    sub: SubscriptionId,
    out: Outbox,
    active: Active,
    mut make: impl FnMut(T, &mut mpsc::UnboundedReceiver<T>) -> Notice,
) {
    if gate.wait_for(|open| *open).await.is_err() {
        return;
    }
    while let Some(item) = rx.recv().await {
        if !active.lock().expect("active lock").contains(&sub) {
            return;
        }
        if out.notify(make(item, &mut rx)).await.is_err() {
            if active.lock().expect("active lock").remove(&sub) {
                out.urgent(Notice::Closed(SubscriptionClosed {
                    subscription: sub,
                    because: ClosedBecause::Lagged,
                }));
            }
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_full_queue_cannot_silently_drop_a_subscription_close() {
        let (queue, receiver) = mpsc::channel(1);
        let writer = tokio::spawn(async move {
            let _receiver = receiver;
            std::future::pending::<()>().await;
        });
        let out = Outbox {
            queue,
            writer: writer.abort_handle(),
            lag_after: Duration::from_millis(100),
            permits: Arc::new(Semaphore::new(1)),
        };
        let closed = |id| {
            Notice::Closed(SubscriptionClosed {
                subscription: SubscriptionId(id),
                because: ClosedBecause::Lagged,
            })
        };
        out.urgent(closed(1));
        assert_eq!(out.permits.available_permits(), 1);
        tokio::time::timeout(Duration::from_secs(2), out.notify(closed(2)))
            .await
            .expect("a full queue must also be subject to the lag timeout")
            .expect_err("no queue space");
        assert!(!out.queue.is_closed());
        out.urgent(closed(2));
        tokio::time::timeout(Duration::from_secs(2), out.queue.closed())
            .await
            .expect("the reader must wake up and disconnect the client");
        assert!(writer.await.unwrap_err().is_cancelled());
    }
}

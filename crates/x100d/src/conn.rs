use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures_util::stream::{SplitSink, SplitStream};
use futures_util::{SinkExt, StreamExt};
use serde_json::Value;
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::UnixStream;
use tokio::net::unix::{OwnedReadHalf, OwnedWriteHalf};
use tokio::sync::{OwnedSemaphorePermit, Semaphore, mpsc, watch};
use tokio::task::{AbortHandle, JoinHandle, JoinSet};
use tokio::time::{Instant, Interval, MissedTickBehavior};
use tokio_tungstenite::tungstenite;
use tokio_tungstenite::tungstenite::Message as Frame;
use tokio_tungstenite::tungstenite::protocol::CloseFrame;
use tokio_tungstenite::tungstenite::protocol::frame::coding::CloseCode;
use x100_core::bytes::Bytes;
use x100_core::id::ComputerId;
use x100_proto::{
    BUILD, BadLine, Call, ChallengeRequest, ClosedBecause, ErrorCode, EventNotice, Hello, Id,
    JoinComputer, Message, Method, Notice, PROTOCOL_VERSION, ProveChallenge, RedeemPairing,
    Request, Response, RpcError, Subscribe, SubscribeTerminal, SubscribeThread, Subscribed,
    SubscriptionClosed, SubscriptionId, TerminalNotice, TerminalSubscribed, ThreadNotice,
    ThreadSubscribed, Unsubscribe, Welcome, handshake,
};

use crate::gateway::auth::CHALLENGE_LEN;
use crate::gateway::image::Arriving;
use crate::gateway::scope::{APPROVES_A_PATH, NOT_FROM_A_COMPUTER, Scope, scope};
use crate::gateway::{self, Guest, Socket};
use crate::hub::{Hub, NewProject, Registered};
use crate::methods::gateway::{Denial, approves_a_path, prove, redeem};
use crate::methods::{self, blocking, store_error};

const RESERVE: usize = 16;

type Active = Arc<Mutex<HashSet<SubscriptionId>>>;

pub(crate) const PHONE_MAX_INBOUND: usize = 64 * 1024;

const PHONE_MAX_OUTBOUND: usize = 8 * 1024 * 1024;

#[allow(clippy::large_enum_variant)]
enum Outgoing {
    Message(Message),
    Close(CloseCode),
}

struct Queued {
    message: Outgoing,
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
        let message = Outgoing::Message(Message::Response(response));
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
                    message: Outgoing::Message(Message::Notice(notice)),
                    _permit: Some(permit),
                    gates: Vec::new(),
                })
                .await
                .map_err(drop)
        })
        .await
        .map_err(drop)?
    }

    fn close(&self, code: CloseCode) {
        self.push(Outgoing::Close(code));
    }

    fn urgent(&self, notice: Notice) {
        self.push(Outgoing::Message(Message::Notice(notice)));
    }

    fn push(&self, message: Outgoing) {
        let queued = Queued {
            message,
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
    peer: Peer,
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

enum Peer {
    Local,
    Phone(Box<Phone>),
}

struct Phone {
    session: gateway::Session,
    guest: Option<Guest>,
    challenge: Option<(Bytes, [u8; CHALLENGE_LEN])>,
    arriving: Arriving,
}

enum Reader {
    Lines {
        read: BufReader<OwnedReadHalf>,
        max: usize,
    },
    Frames {
        frames: SplitStream<Socket>,
        silent_at_most: Duration,
    },
}

#[allow(clippy::large_enum_variant)]
enum Writer {
    Lines(OwnedWriteHalf),
    Frames {
        sink: SplitSink<Socket, Frame>,
        ping_every: Duration,
        send_within: Duration,
    },
}

enum Inbound {
    Message(Vec<u8>),
    Binary,
    TooLong,
    End,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum After {
    Go,
    Close,
}

pub(crate) async fn serve(hub: Arc<Hub>, stream: UnixStream, shutdown: watch::Receiver<bool>) {
    let _conn_guard = hub.track_connection();
    let (read, write) = stream.into_split();
    let reader = Reader::Lines {
        read: BufReader::new(read),
        max: hub.config.max_line,
    };
    let writer = Writer::Lines(write);
    run(
        hub,
        Peer::Local,
        reader,
        writer,
        std::future::pending(),
        shutdown,
    )
    .await;
}

pub(crate) async fn serve_phone(
    hub: Arc<Hub>,
    socket: Socket,
    session: gateway::Session,
    killed: impl Future<Output = ()> + Send + 'static,
    shutdown: watch::Receiver<bool>,
) {
    let (write, read) = socket.split();
    let peer = Peer::Phone(Box::new(Phone {
        session,
        guest: None,
        challenge: None,
        arriving: Arriving::default(),
    }));
    let ping_every = hub.config.phone_ping_every;
    let silent_at_most = ping_every + hub.config.phone_pong_within;
    let reader = Reader::Frames {
        frames: read,
        silent_at_most,
    };
    let writer = Writer::Frames {
        sink: write,
        ping_every,
        send_within: silent_at_most,
    };
    run(hub, peer, reader, writer, killed, shutdown).await;
}

async fn run(
    hub: Arc<Hub>,
    peer: Peer,
    mut reader: Reader,
    write: Writer,
    killed: impl Future<Output = ()> + Send + 'static,
    shutdown: watch::Receiver<bool>,
) {
    let hub_stop = Arc::clone(&hub);
    let (queue_tx, queue) = mpsc::channel(hub.config.queue_capacity + RESERVE);
    let active: Active = Arc::default();
    let mut writer = JoinSet::new();
    let writing = write_loop(write, queue, Arc::clone(&active));
    let task = writer.spawn(async move {
        tokio::select! {
            biased;
            () = killed => {}
            () = writing => {}
        }
    });
    let out = Outbox {
        writer: task,
        queue: queue_tx,
        permits: Arc::new(Semaphore::new(hub.config.queue_capacity)),
        lag_after: hub.config.lag_after,
    };
    let mut conn = Conn {
        hub,
        peer,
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
    let end = conn.read_requests(&mut reader, shutdown).await;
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
    if end == End::TooLong
        && let Reader::Lines { mut read, .. } = reader
    {
        let _ = tokio::time::timeout(
            Duration::from_secs(1),
            tokio::io::copy(&mut read, &mut tokio::io::sink()),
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

enum Line {
    Read,
    Eof,
    TooLong,
}

async fn read_line<R: AsyncBufRead + Unpin>(
    r: &mut R,
    buf: &mut Vec<u8>,
    max: usize,
) -> std::io::Result<Line> {
    loop {
        let chunk = r.fill_buf().await?;
        if chunk.is_empty() {
            return Ok(Line::Eof);
        }
        let end = chunk.iter().position(|b| *b == b'\n');
        let take = end.unwrap_or(chunk.len());
        if buf.len() + take > max {
            return Ok(Line::TooLong);
        }
        buf.extend_from_slice(&chunk[..take]);
        r.consume(take + usize::from(end.is_some()));
        if end.is_some() {
            return Ok(Line::Read);
        }
    }
}

impl Reader {
    async fn next(&mut self) -> Inbound {
        match self {
            Reader::Lines { read, max } => {
                let mut buf = Vec::new();
                match read_line(read, &mut buf, *max).await {
                    Ok(Line::Read) => Inbound::Message(buf),
                    Ok(Line::TooLong) => Inbound::TooLong,
                    Ok(Line::Eof) | Err(_) => Inbound::End,
                }
            }
            Reader::Frames {
                frames,
                silent_at_most,
            } => loop {
                let Ok(frame) = tokio::time::timeout(*silent_at_most, frames.next()).await else {
                    return Inbound::End;
                };
                return match frame {
                    Some(Ok(Frame::Text(text))) => Inbound::Message(text.as_bytes().to_vec()),
                    Some(Ok(Frame::Binary(_))) => Inbound::Binary,
                    Some(Ok(Frame::Ping(_) | Frame::Pong(_) | Frame::Frame(_))) => continue,
                    Some(Err(tungstenite::Error::Capacity(_))) => Inbound::TooLong,
                    Some(Ok(Frame::Close(_)) | Err(_)) | None => Inbound::End,
                };
            },
        }
    }

    fn max(&self) -> usize {
        match self {
            Reader::Lines { max, .. } => *max,
            Reader::Frames { .. } => PHONE_MAX_INBOUND,
        }
    }
}

impl Writer {
    async fn send(&mut self, message: Message) -> Result<(), ()> {
        match self {
            Writer::Lines(write) => {
                let mut line = message.to_line();
                line.push('\n');
                write.write_all(line.as_bytes()).await.map_err(drop)
            }
            Writer::Frames {
                sink, send_within, ..
            } => {
                let mut text = message.to_line();
                if text.len() > PHONE_MAX_OUTBOUND {
                    let Message::Response(response) = message else {
                        let _ = sink.send(close_frame(CloseCode::Size)).await;
                        return Err(());
                    };
                    let error = RpcError::new(
                        ErrorCode::TooLarge,
                        format!("a message is at most {PHONE_MAX_OUTBOUND} bytes"),
                    );
                    text = Message::Response(Response::err(response.id, error)).to_line();
                }
                tokio::time::timeout(*send_within, sink.send(Frame::text(text)))
                    .await
                    .map_err(drop)?
                    .map_err(drop)
            }
        }
    }

    fn pings(&self) -> Option<Interval> {
        let Writer::Frames { ping_every, .. } = self else {
            return None;
        };
        let mut pings = tokio::time::interval_at(Instant::now() + *ping_every, *ping_every);
        pings.set_missed_tick_behavior(MissedTickBehavior::Delay);
        Some(pings)
    }

    async fn ping(&mut self) -> Result<(), ()> {
        let Writer::Frames {
            sink, send_within, ..
        } = self
        else {
            return Ok(());
        };
        let ping = sink.send(Frame::Ping(Default::default()));
        tokio::time::timeout(*send_within, ping)
            .await
            .map_err(drop)?
            .map_err(drop)
    }

    async fn close(&mut self, code: CloseCode) {
        if let Writer::Frames { sink, .. } = self {
            let _ = sink.send(close_frame(code)).await;
        }
    }

    async fn finish(self) {
        match self {
            Writer::Lines(mut write) => {
                let _ = write.shutdown().await;
            }
            Writer::Frames { mut sink, .. } => {
                let _ = sink.close().await;
            }
        }
    }
}

fn close_frame(code: CloseCode) -> Frame {
    Frame::Close(Some(CloseFrame {
        code,
        reason: Default::default(),
    }))
}

async fn tick(pings: &mut Option<Interval>) {
    match pings {
        Some(pings) => {
            pings.tick().await;
        }
        None => std::future::pending().await,
    }
}

async fn write_loop(mut write: Writer, mut queue: mpsc::Receiver<Queued>, active: Active) {
    let mut pings = write.pings();
    loop {
        let queued = tokio::select! {
            queued = queue.recv() => queued,
            () = tick(&mut pings) => {
                if write.ping().await.is_err() {
                    return;
                }
                continue;
            }
        };
        let Some(Queued {
            message,
            _permit,
            gates,
        }) = queued
        else {
            break;
        };
        let message = match message {
            Outgoing::Message(message) => message,
            Outgoing::Close(code) => {
                write.close(code).await;
                break;
            }
        };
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
        if write.send(message).await.is_err() {
            return;
        }
        for gate in gates {
            let _ = gate.send(true);
        }
    }
    write.finish().await;
}

fn refused() -> RpcError {
    RpcError::new(ErrorCode::NotFound, "refused")
}

fn without_not_found(mut error: RpcError) -> RpcError {
    if error.code == ErrorCode::NotFound {
        error.code = ErrorCode::WrongState;
    }
    error
}

fn before_hello() -> RpcError {
    RpcError::new(ErrorCode::InvalidRequest, "the first request must be hello")
}

impl Conn {
    async fn read_requests(
        &mut self,
        reader: &mut Reader,
        mut shutdown: watch::Receiver<bool>,
    ) -> End {
        let max = reader.max();
        loop {
            let inbound = tokio::select! {
                biased;
                _ = shutdown.changed() => {
                    self.close_all(ClosedBecause::Shutdown);
                    return End::Drain;
                }
                () = self.out.queue.closed() => return End::WriteStopped,
                inbound = reader.next() => inbound,
            };
            match inbound {
                Inbound::Message(bytes) => {
                    match self.handle(&bytes).await {
                        Err(()) => return End::WriteStopped,
                        Ok(After::Close) => return End::Drain,
                        Ok(After::Go) => {}
                    }
                    if self.other_build {
                        return End::Drain;
                    }
                }
                Inbound::Binary => {
                    self.out.close(CloseCode::Unsupported);
                    return End::Drain;
                }
                Inbound::TooLong => {
                    let error = RpcError::new(
                        ErrorCode::TooLarge,
                        format!("a line is at most {max} bytes"),
                    );
                    return match self.respond(Response::err(None, error)).await {
                        Ok(()) => End::TooLong,
                        Err(()) => End::WriteStopped,
                    };
                }
                Inbound::End => return End::Drain,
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

    async fn handle(&mut self, line: &[u8]) -> Result<After, ()> {
        let mut after = After::Go;
        let parsed = match std::str::from_utf8(line) {
            Ok(text) => match self.refuse_unsigned(text) {
                Some(refusal) => {
                    self.respond(refusal).await?;
                    return Ok(After::Close);
                }
                None => match self.refuse_other_build(text) {
                    Some(refused) => Err(refused),
                    None => Message::parse(text),
                },
            },
            Err(e) => Err(BadLine {
                id: None,
                error: RpcError::new(ErrorCode::ParseError, e.to_string()),
            }),
        };
        let response = match parsed {
            Ok(Message::Request(Request { id, call })) => {
                let (outcome, then) = self.request(call).await;
                after = then;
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
        self.respond(response).await?;
        Ok(after)
    }

    fn refuse_unsigned(&self, line: &str) -> Option<Response> {
        let Peer::Phone(phone) = &self.peer else {
            return None;
        };
        if phone.guest.is_some() {
            return None;
        }
        let v: Value = serde_json::from_str(line).ok()?;
        let method = v["method"].as_str()?;
        let open = [
            Hello::NAME,
            RedeemPairing::NAME,
            JoinComputer::NAME,
            ChallengeRequest::NAME,
            ProveChallenge::NAME,
        ];
        if open.contains(&method) {
            return None;
        }
        let id: Option<Id> = serde_json::from_value(v["id"].clone()).ok();
        Some(Response::err(id, refused()))
    }

    async fn request(&mut self, call: Call) -> (Result<Value, RpcError>, After) {
        match self.peer {
            Peer::Local => (self.local(call).await, After::Go),
            Peer::Phone(_) => self.phone(call).await,
        }
    }

    async fn local(&mut self, call: Call) -> Result<Value, RpcError> {
        if !self.said_hello {
            return match call {
                Call::Hello(h) => self.hello(h),
                _ => Err(before_hello()),
            };
        }
        match call {
            Call::Hello(_) => Err(RpcError::new(
                ErrorCode::InvalidRequest,
                "hello was said already",
            )),
            Call::RedeemPairing(_)
            | Call::ChallengeRequest(_)
            | Call::ProveChallenge(_)
            | Call::JoinComputer(_)
            | Call::ReadComputer(_)
            | Call::DeliverMessage(_)
            | Call::LeaveComputer(_)
            | Call::UploadImagePart(_) => Err(RpcError::new(
                ErrorCode::InvalidRequest,
                "only a connection to the gateway answers this",
            )),
            other => self.dispatch(other).await,
        }
    }

    async fn phone(&mut self, call: Call) -> (Result<Value, RpcError>, After) {
        let Conn {
            hub,
            peer: Peer::Phone(phone),
            said_hello,
            ..
        } = self
        else {
            unreachable!("a phone's request")
        };
        let allowed = scope(&call);
        let signed_in = match call {
            Call::Hello(h) => {
                *said_hello = h.protocol == PROTOCOL_VERSION;
                return (phone_hello(&h, phone.guest.is_some()), After::Go);
            }
            Call::RedeemPairing(p) => {
                let redeemed = redeem(hub, p).await;
                return phone.settle(redeemed);
            }
            Call::JoinComputer(p) => {
                let joined = methods::computers::join(hub, p).await;
                return phone.settle(joined);
            }
            Call::ChallengeRequest(p) => {
                return (phone.challenge(p), After::Go);
            }
            Call::ProveChallenge(p) => {
                let proven = prove(hub, &phone.session, phone.challenge.take(), p);
                let proven = proven.map(|guest| {
                    phone.guest = Some(guest);
                    x100_proto::Done {}
                });
                return phone.settle(proven);
            }
            call => phone.guest.map(|guest| (guest, call)),
        };
        let Some((guest, call)) = signed_in else {
            return (Err(refused()), After::Close);
        };
        let known = hub.log.with_state(|s| match guest {
            Guest::Phone(device) => s.device(device).is_some(),
            Guest::Computer(computer) => s.computer(computer).is_some(),
        });
        if !known {
            return (Err(refused()), After::Close);
        }
        if let Guest::Computer(computer) = guest {
            if !*said_hello {
                return (Err(before_hello()), After::Go);
            }
            let answered = linked(hub, computer, call).await;
            return (answered.map_err(without_not_found), After::Go);
        }
        if allowed == Scope::Computer {
            let denied = RpcError::new(ErrorCode::Rejected, "only a linked computer asks this");
            return (Err(denied), After::Go);
        }
        if let Scope::Denied(why) = allowed {
            return (Err(RpcError::new(ErrorCode::Rejected, why)), After::Go);
        }
        if !*said_hello {
            return (Err(before_hello()), After::Go);
        }
        if approves_a_path(hub, &call) {
            let denied = RpcError::new(ErrorCode::Rejected, APPROVES_A_PATH);
            return (Err(denied), After::Go);
        }
        let outcome = match call {
            Call::ReadMergeDiff(p) => methods::merge_diff_for_a_phone(hub, p).await,
            Call::ReadFile(p) => methods::image_for_a_phone(hub, p).await,
            Call::UploadImagePart(p) => {
                let taken = phone.arriving.take(p);
                methods::image_from_a_phone(hub, taken).await
            }
            call => self.dispatch(call).await,
        };
        (outcome.map_err(without_not_found), After::Go)
    }

    async fn dispatch(&mut self, call: Call) -> Result<Value, RpcError> {
        match call {
            Call::Subscribe(p) => self.subscribe(p).await,
            Call::Unsubscribe(p) => self.unsubscribe(p),
            Call::SubscribeThread(p) => self.subscribe_thread(p).await,
            Call::SubscribeTerminal(p) => self.subscribe_terminal(p).await,
            other => methods::call(&self.hub, other).await,
        }
    }

    fn refuse_other_build(&mut self, line: &str) -> Option<BadLine> {
        if self.said_hello || matches!(self.peer, Peer::Phone(_)) {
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
        let mut registered = blocking(move || hub.register(p.resume, p.only.as_ref())).await?;
        let phone = matches!(self.peer, Peer::Phone(_));
        let mut snapshot = registered.snapshot.take();
        let added = std::mem::take(&mut registered.added);
        if let Some(snapshot) = snapshot.as_mut().filter(|_| phone) {
            snapshot.daemon = snapshot.daemon.projects_only();
        }
        let (id, gate) = self.new_subscription();
        self.events = Some(id);
        let task = tokio::spawn(follow_logs(
            registered,
            id,
            gate,
            self.out.clone(),
            Arc::clone(&self.active),
            phone,
        ));
        self.subs.insert(id, task);
        Ok(serde_json::to_value(Subscribed {
            subscription: id,
            snapshot,
            added,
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
                Some(Notice::ThreadRows(ThreadNotice {
                    subscription: id,
                    rows,
                    cursor,
                }))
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
                Some(Notice::TerminalChunk(TerminalNotice {
                    subscription: id,
                    position,
                    chunk,
                }))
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

impl Phone {
    fn settle(
        &mut self,
        outcome: Result<impl serde::Serialize, Denial>,
    ) -> (Result<Value, RpcError>, After) {
        match outcome {
            Ok(done) => {
                self.session.succeeded();
                (
                    Ok(serde_json::to_value(done).expect("results serialise")),
                    After::Go,
                )
            }
            Err(Denial::Refused) => {
                self.session.failed();
                (Err(refused()), After::Close)
            }
            Err(Denial::Error(error)) => (Err(error), After::Go),
        }
    }

    fn challenge(&mut self, p: ChallengeRequest) -> Result<Value, RpcError> {
        let challenge = methods::gateway::challenge(&p.key)?;
        self.challenge = Some((p.key, challenge));
        let issued = x100_proto::ChallengeIssued {
            challenge: Bytes(challenge.to_vec()),
        };
        Ok(serde_json::to_value(issued).expect("results serialise"))
    }
}

async fn linked(hub: &Arc<Hub>, computer: ComputerId, call: Call) -> Result<Value, RpcError> {
    use methods::computers::{deliver, leave, read};
    match call {
        Call::ReadComputer(p) => methods::out(read(hub, computer, p).await),
        Call::DeliverMessage(p) => methods::out(deliver(hub, computer, p).await),
        Call::LeaveComputer(_) => methods::out(leave(hub, computer).await),
        _ => Err(RpcError::new(ErrorCode::Rejected, NOT_FROM_A_COMPUTER)),
    }
}

fn phone_hello(hello: &Hello, signed_in: bool) -> Result<Value, RpcError> {
    if hello.protocol != PROTOCOL_VERSION {
        return Err(RpcError::new(
            ErrorCode::UnsupportedProtocol,
            format!("this daemon speaks protocol {PROTOCOL_VERSION}"),
        ));
    }
    let welcome = Welcome {
        protocol: PROTOCOL_VERSION,
        build: if signed_in {
            BUILD.into()
        } else {
            String::new()
        },
        pid: if signed_in { std::process::id() } else { 0 },
        replacing: false,
        busy: None,
    };
    Ok(serde_json::to_value(welcome).expect("results serialise"))
}

async fn follow_logs(
    registered: Registered,
    sub: SubscriptionId,
    mut gate: watch::Receiver<bool>,
    out: Outbox,
    active: Active,
    phone: bool,
) {
    if gate.wait_for(|open| *open).await.is_err() {
        return;
    }
    let Registered {
        daemon,
        projects,
        mut new_projects,
        follows_new,
        ..
    } = registered;
    let mut tasks = JoinSet::new();
    let ctx = |gate: &watch::Receiver<bool>| (gate.clone(), out.clone(), Arc::clone(&active));
    let (g, o, a) = ctx(&gate);
    tasks.spawn(forward(daemon, g, sub, o, a, move |envelope, _| {
        if phone && !envelope.event.changes_project_list() {
            return None;
        }
        Some(Notice::Event(EventNotice::Daemon {
            subscription: sub,
            envelope,
        }))
    }));
    for (project, rx) in projects {
        let (g, o, a) = ctx(&gate);
        tasks.spawn(forward(rx, g, sub, o, a, move |envelope, _| {
            Some(Notice::Event(EventNotice::Project {
                subscription: sub,
                project,
                envelope,
            }))
        }));
    }
    while let Some(NewProject { id: project, store }) = new_projects.recv().await {
        if !follows_new {
            continue;
        }
        let Ok(rx) = blocking(move || store.log.follow_after(None)).await else {
            continue;
        };
        let (g, o, a) = ctx(&gate);
        tasks.spawn(forward(rx, g, sub, o, a, move |envelope, _| {
            Some(Notice::Event(EventNotice::Project {
                subscription: sub,
                project,
                envelope,
            }))
        }));
    }
}

async fn forward<T>(
    mut rx: mpsc::UnboundedReceiver<T>,
    mut gate: watch::Receiver<bool>,
    sub: SubscriptionId,
    out: Outbox,
    active: Active,
    mut make: impl FnMut(T, &mut mpsc::UnboundedReceiver<T>) -> Option<Notice>,
) {
    if gate.wait_for(|open| *open).await.is_err() {
        return;
    }
    while let Some(item) = rx.recv().await {
        if !active.lock().expect("active lock").contains(&sub) {
            return;
        }
        let Some(notice) = make(item, &mut rx) else {
            continue;
        };
        if out.notify(notice).await.is_err() {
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

use std::collections::HashMap;
use std::io;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufWriter};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{mpsc, oneshot};
use tokio::task::JoinHandle;

const READY: u8 = 1;
const LISTEN: u8 = 2;
const LISTENED: u8 = 3;
const OPEN: u8 = 4;
const DATA: u8 = 5;
const EOF: u8 = 6;
const DIAL: u8 = 7;
const UNLISTEN: u8 = 8;

const HOST_OPENED: u32 = 1 << 31;

const MAX_FRAME: usize = 1 << 20;
const CHUNK: usize = 64 * 1024;

struct Frame {
    stream: u32,
    kind: u8,
    payload: Vec<u8>,
}

impl Frame {
    fn new(stream: u32, kind: u8, payload: impl Into<Vec<u8>>) -> Self {
        Self {
            stream,
            kind,
            payload: payload.into(),
        }
    }
}

async fn read_frame(from: &mut (impl AsyncRead + Unpin)) -> io::Result<Option<Frame>> {
    let mut head = [0u8; 9];
    match from.read_exact(&mut head).await {
        Ok(_) => {}
        Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => return Ok(None),
        Err(e) => return Err(e),
    }
    let stream = u32::from_be_bytes(head[0..4].try_into().expect("four bytes"));
    let len = u32::from_be_bytes(head[5..9].try_into().expect("four bytes")) as usize;
    if len > MAX_FRAME {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "frame too long"));
    }
    let mut payload = vec![0u8; len];
    from.read_exact(&mut payload).await?;
    Ok(Some(Frame {
        stream,
        kind: head[4],
        payload,
    }))
}

type Inbox = mpsc::UnboundedSender<Option<Vec<u8>>>;

#[derive(Clone)]
struct Mux {
    out: mpsc::UnboundedSender<Frame>,
    streams: Arc<Mutex<HashMap<u32, Inbox>>>,
}

impl Mux {
    fn new(to: impl AsyncWrite + Unpin + Send + 'static) -> (Self, JoinHandle<()>) {
        let (out, mut frames) = mpsc::unbounded_channel::<Frame>();
        let writer = tokio::spawn(async move {
            let mut to = BufWriter::new(to);
            while let Some(first) = frames.recv().await {
                let mut next = Some(first);
                while let Some(f) = next {
                    let len = u32::try_from(f.payload.len()).expect("frames are small");
                    let mut head = [0u8; 9];
                    head[0..4].copy_from_slice(&f.stream.to_be_bytes());
                    head[4] = f.kind;
                    head[5..9].copy_from_slice(&len.to_be_bytes());
                    if to.write_all(&head).await.is_err() || to.write_all(&f.payload).await.is_err()
                    {
                        return;
                    }
                    next = frames.try_recv().ok();
                }
                if to.flush().await.is_err() {
                    return;
                }
            }
        });
        let mux = Self {
            out,
            streams: Arc::default(),
        };
        (mux, writer)
    }

    fn send(&self, frame: Frame) {
        let _ = self.out.send(frame);
    }

    fn register(&self, stream: u32) -> mpsc::UnboundedReceiver<Option<Vec<u8>>> {
        let (tx, rx) = mpsc::unbounded_channel();
        self.streams.lock().expect("tunnel lock").insert(stream, tx);
        rx
    }

    fn deliver(&self, frame: Frame) {
        let streams = self.streams.lock().expect("tunnel lock");
        if let Some(inbox) = streams.get(&frame.stream) {
            let data = (frame.kind == DATA).then_some(frame.payload);
            let _ = inbox.send(data);
        }
    }

    fn refuse(&self, stream: u32) {
        self.send(Frame::new(stream, EOF, []));
        self.streams.lock().expect("tunnel lock").remove(&stream);
    }

    async fn pump(
        self,
        stream: u32,
        socket: TcpStream,
        mut inbox: mpsc::UnboundedReceiver<Option<Vec<u8>>>,
    ) {
        let _ = socket.set_nodelay(true);
        let (mut read, mut write) = socket.into_split();
        let reading = async {
            let mut buf = vec![0u8; CHUNK];
            loop {
                match read.read(&mut buf).await {
                    Ok(0) | Err(_) => break,
                    Ok(n) => self.send(Frame::new(stream, DATA, &buf[..n])),
                }
            }
            self.send(Frame::new(stream, EOF, []));
        };
        let writing = async {
            while let Some(Some(data)) = inbox.recv().await {
                if write.write_all(&data).await.is_err() {
                    break;
                }
            }
            let _ = write.shutdown().await;
        };
        tokio::join!(reading, writing);
        self.streams.lock().expect("tunnel lock").remove(&stream);
    }
}

pub async fn inside(
    from_host: impl AsyncRead + Unpin,
    to_host: impl AsyncWrite + Unpin + Send + 'static,
) -> io::Result<()> {
    let (mux, _writer) = Mux::new(to_host);
    mux.send(Frame::new(0, READY, []));
    let mut from_host = from_host;
    let next_stream = Arc::new(std::sync::atomic::AtomicU32::new(1));
    let mut listening: HashMap<SocketAddr, JoinHandle<()>> = HashMap::new();
    while let Some(frame) = read_frame(&mut from_host).await? {
        match frame.kind {
            LISTEN => {
                let answer = match listen(&frame.payload).await {
                    Ok(listener) => {
                        let addr = listener.local_addr()?;
                        let task = tokio::spawn(accept(
                            listener,
                            addr.port(),
                            mux.clone(),
                            Arc::clone(&next_stream),
                        ));
                        listening.insert(addr, task);
                        String::new()
                    }
                    Err(e) => e.to_string(),
                };
                mux.send(Frame::new(frame.stream, LISTENED, answer));
            }
            UNLISTEN => {
                if let Some(task) = address(&frame.payload).and_then(|a| listening.remove(&a)) {
                    task.abort();
                    let _ = task.await;
                }
            }
            DIAL => {
                let inbox = mux.register(frame.stream);
                let port = <[u8; 2]>::try_from(frame.payload.as_slice()).map(u16::from_be_bytes);
                tokio::spawn(dial(mux.clone(), frame.stream, port.ok(), inbox));
            }
            DATA | EOF => mux.deliver(frame),
            _ => {}
        }
    }
    Ok(())
}

async fn dial(
    mux: Mux,
    stream: u32,
    port: Option<u16>,
    inbox: mpsc::UnboundedReceiver<Option<Vec<u8>>>,
) {
    let mut socket = None;
    if let Some(port) = port {
        for ip in [
            std::net::IpAddr::from(std::net::Ipv4Addr::LOCALHOST),
            std::net::Ipv6Addr::LOCALHOST.into(),
        ] {
            if let Ok(s) = TcpStream::connect((ip, port)).await {
                socket = Some(s);
                break;
            }
        }
    }
    match socket {
        Some(socket) => mux.pump(stream, socket, inbox).await,
        None => mux.refuse(stream),
    }
}

fn address(payload: &[u8]) -> Option<SocketAddr> {
    std::str::from_utf8(payload).ok()?.parse().ok()
}

async fn listen(payload: &[u8]) -> io::Result<TcpListener> {
    let addr = address(payload)
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "not an address"))?;
    TcpListener::bind(addr).await
}

async fn accept(
    listener: TcpListener,
    port: u16,
    mux: Mux,
    next: Arc<std::sync::atomic::AtomicU32>,
) {
    while let Ok((socket, _)) = listener.accept().await {
        let stream = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let inbox = mux.register(stream);
        mux.send(Frame::new(stream, OPEN, port.to_be_bytes()));
        tokio::spawn(mux.clone().pump(stream, socket, inbox));
    }
}

pub(crate) struct Host {
    mux: Mux,
    routes: Arc<Mutex<HashMap<u16, SocketAddr>>>,
    answers: Arc<Mutex<HashMap<u32, oneshot::Sender<String>>>>,
    next_request: std::sync::atomic::AtomicU32,
    next_dial: std::sync::atomic::AtomicU32,
    tasks: Vec<JoinHandle<()>>,
}

impl Drop for Host {
    fn drop(&mut self) {
        for task in &self.tasks {
            task.abort();
        }
    }
}

impl Host {
    pub(crate) async fn start(
        from_inside: impl AsyncRead + Unpin + Send + 'static,
        to_inside: impl AsyncWrite + Unpin + Send + 'static,
        wait: Duration,
    ) -> io::Result<Host> {
        let (mux, writer) = Mux::new(to_inside);
        let routes: Arc<Mutex<HashMap<u16, SocketAddr>>> = Arc::default();
        let answers: Arc<Mutex<HashMap<u32, oneshot::Sender<String>>>> = Arc::default();
        let (ready_tx, ready) = oneshot::channel();
        let reader = tokio::spawn({
            let (mux, routes, answers) = (mux.clone(), Arc::clone(&routes), Arc::clone(&answers));
            async move {
                let mut from_inside = from_inside;
                let mut ready_tx = Some(ready_tx);
                while let Ok(Some(frame)) = read_frame(&mut from_inside).await {
                    match frame.kind {
                        READY => {
                            if let Some(tx) = ready_tx.take() {
                                let _ = tx.send(());
                            }
                        }
                        LISTENED => {
                            let answer = String::from_utf8_lossy(&frame.payload).into_owned();
                            let waiting =
                                answers.lock().expect("tunnel lock").remove(&frame.stream);
                            if let Some(tx) = waiting {
                                let _ = tx.send(answer);
                            }
                        }
                        OPEN => open(&mux, &routes, frame),
                        DATA | EOF => mux.deliver(frame),
                        _ => {}
                    }
                }
            }
        });
        let host = Host {
            mux,
            routes,
            answers,
            next_request: std::sync::atomic::AtomicU32::new(1),
            next_dial: std::sync::atomic::AtomicU32::new(0),
            tasks: vec![reader, writer],
        };
        match tokio::time::timeout(wait, ready).await {
            Ok(Ok(())) => Ok(host),
            Ok(Err(_)) => Err(io::Error::other(
                "the sandbox's helper ended before it was ready",
            )),
            Err(_) => Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "the sandbox's helper did not say it was ready",
            )),
        }
    }

    pub(crate) async fn forward(&self, to: SocketAddr) -> io::Result<()> {
        if !to.ip().is_loopback() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("{to} is not a loopback address"),
            ));
        }
        let request = self
            .next_request
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let (tx, rx) = oneshot::channel();
        self.answers
            .lock()
            .expect("tunnel lock")
            .insert(request, tx);
        self.routes
            .lock()
            .expect("tunnel lock")
            .insert(to.port(), to);
        self.mux
            .send(Frame::new(request, LISTEN, to.to_string().into_bytes()));
        let answer = tokio::time::timeout(Duration::from_secs(10), rx)
            .await
            .map_err(|_| io::Error::new(io::ErrorKind::TimedOut, "no answer from the sandbox"))?
            .map_err(|_| io::Error::other("the sandbox's helper has ended"))?;
        if answer.is_empty() {
            Ok(())
        } else {
            Err(io::Error::other(format!("inside the sandbox: {answer}")))
        }
    }

    pub(crate) fn unforward(&self, to: SocketAddr) {
        let mut routes = self.routes.lock().expect("tunnel lock");
        if routes.get(&to.port()) == Some(&to) {
            routes.remove(&to.port());
        }
        drop(routes);
        self.mux
            .send(Frame::new(0, UNLISTEN, to.to_string().into_bytes()));
    }
}

impl Host {
    pub(crate) async fn dial(&self, port: u16, socket: TcpStream) {
        let n = self
            .next_dial
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let stream = HOST_OPENED | (n & !HOST_OPENED);
        let inbox = self.mux.register(stream);
        self.mux.send(Frame::new(stream, DIAL, port.to_be_bytes()));
        self.mux.clone().pump(stream, socket, inbox).await;
    }
}

fn open(mux: &Mux, routes: &Mutex<HashMap<u16, SocketAddr>>, frame: Frame) {
    let stream = frame.stream;
    let inbox = mux.register(stream);
    let port = <[u8; 2]>::try_from(frame.payload.as_slice()).map(u16::from_be_bytes);
    let to = port
        .ok()
        .and_then(|p| routes.lock().expect("tunnel lock").get(&p).copied());
    let mux = mux.clone();
    tokio::spawn(async move {
        let socket = match to {
            Some(to) => TcpStream::connect(to).await.ok(),
            None => None,
        };
        match socket {
            Some(socket) => mux.pump(stream, socket, inbox).await,
            None => mux.refuse(stream),
        }
    });
}

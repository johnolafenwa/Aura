//! The service: its addresses, and what their connections have in common.

use std::io::{self, BufReader, Read, Write};
use std::net::{Shutdown, SocketAddr, TcpListener, TcpStream, ToSocketAddrs};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use crate::fault::{fault, Fault};
use crate::frame::{self, Frame, ReadError};
use crate::json::object;
use crate::rank::Rank;
use crate::settings::Config;

const READ_LIMIT: Duration = Duration::from_secs(60);
const WRITE_LIMIT: Duration = Duration::from_secs(30);
/// How many bytes of answers are gathered at most, but for the last one.
const MOST_GATHERED: usize = 1 << 16;
const CLOSE_LIMIT: Duration = Duration::from_secs(1);

/// Why a client is no longer served.
pub enum Stop {
    Gone,
    Fault(Fault),
}

impl From<io::Error> for Stop {
    fn from(_: io::Error) -> Self {
        Stop::Gone
    }
}

impl From<Fault> for Stop {
    fn from(fault: Fault) -> Self {
        Stop::Fault(fault)
    }
}

/// The server's end of a connection. Answers are gathered and sent before it waits.
pub struct Link {
    reader: BufReader<TcpStream>,
    out: Vec<u8>,
}

impl Link {
    pub fn new(stream: TcpStream) -> io::Result<Link> {
        stream.set_nodelay(true)?;
        stream.set_read_timeout(Some(READ_LIMIT))?;
        stream.set_write_timeout(Some(WRITE_LIMIT))?;
        Ok(Link {
            reader: BufReader::new(stream),
            out: Vec::new(),
        })
    }

    pub fn read(&mut self) -> Result<Frame, Stop> {
        if !frame::is_buffered(&self.reader) {
            self.flush()?;
        }
        frame::read(&mut self.reader).map_err(|error| match error {
            ReadError::Gone => Stop::Gone,
            ReadError::Bad(detail) => Stop::Fault(fault("frame", detail)),
        })
    }

    pub fn send(&mut self, kind: u8, payload: &[u8]) -> io::Result<()> {
        frame::write(kind, payload, &mut self.out);
        self.flush_if_large()
    }

    /// Sends a whole frame.
    pub fn send_frame(&mut self, frame: &[u8]) -> io::Result<()> {
        self.out.extend_from_slice(frame);
        self.flush_if_large()
    }

    fn flush_if_large(&mut self) -> io::Result<()> {
        if self.out.len() >= MOST_GATHERED {
            self.flush()?;
        }
        Ok(())
    }

    pub fn flush(&mut self) -> io::Result<()> {
        if !self.out.is_empty() {
            let sent = self.reader.get_mut().write_all(&self.out);
            self.out.clear();
            sent?;
        }
        Ok(())
    }

    /// Tells the client about a fault that does not end the session.
    pub fn send_fault(&mut self, fault: &Fault) -> io::Result<()> {
        self.send_error(fault, false)
    }

    pub fn send_goodbye(&mut self, received: u64) -> io::Result<()> {
        // Not through a JSON value: the front takes any 64-bit number.
        self.send(
            frame::GOODBYE,
            format!("{{\"received\":{received}}}").as_bytes(),
        )
    }

    fn send_error(&mut self, fault: &Fault, fatal: bool) -> io::Result<()> {
        let error = object([
            ("code", fault.code.as_str().into()),
            ("detail", fault.detail.as_str().into()),
            ("fatal", fatal.into()),
        ]);
        self.send(frame::ERROR, error.to_json().as_bytes())
    }

    /// Ends the connection. After a fault, the client gets a moment to read about it.
    pub fn finish(mut self, result: Result<(), Stop>) {
        let Err(Stop::Fault(fault)) = result else {
            let _ = self.flush();
            return;
        };
        if self
            .send_error(&fault, true)
            .and_then(|()| self.flush())
            .is_ok()
        {
            let _ = self.drain();
        }
    }

    fn drain(&mut self) -> io::Result<()> {
        let stream = self.reader.get_mut();
        stream.shutdown(Shutdown::Write)?;
        let end = Instant::now() + CLOSE_LIMIT;
        let mut waste = [0; 4096];
        loop {
            let left = end.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Ok(());
            }
            stream.set_read_timeout(Some(left))?;
            if stream.read(&mut waste)? == 0 {
                return Ok(());
            }
        }
    }
}

/// One listening address with its thread.
struct Port {
    address: SocketAddr,
    /// The client that is served now.
    client: Arc<Mutex<Option<TcpStream>>>,
    thread: JoinHandle<()>,
}

pub struct Service {
    front: Port,
    ranks: Vec<Port>,
    stopped: Arc<AtomicBool>,
}

impl Service {
    pub fn start(config: Arc<Config>, address: &str) -> io::Result<Service> {
        let address = address
            .to_socket_addrs()?
            .next()
            .ok_or(io::ErrorKind::InvalidInput)?;
        let stopped = Arc::new(AtomicBool::new(false));
        let front = TcpListener::bind(address)?;
        let host = front.local_addr()?.ip();
        let listeners: Vec<TcpListener> = (0..config.settings.ranks)
            .map(|_| TcpListener::bind((host, 0)))
            .collect::<io::Result<_>>()?;
        let mut ranks = Vec::new();
        for (rank, listener) in listeners.into_iter().enumerate() {
            let mut rank = Rank::new(config.clone(), rank);
            ranks.push(Port::open(listener, &stopped, move |stream| {
                rank.serve(stream)
            })?);
        }
        let addresses: Vec<String> = ranks.iter().map(|port| port.address.to_string()).collect();
        let front = Port::open(front, &stopped, move |stream| {
            serve_front(stream, &addresses)
        })?;
        Ok(Service {
            front,
            ranks,
            stopped,
        })
    }

    pub fn front(&self) -> SocketAddr {
        self.front.address
    }

    pub fn rank(&self, rank: usize) -> SocketAddr {
        self.ranks[rank].address
    }

    pub fn wait(self) {
        for port in self.ranks.into_iter().chain([self.front]) {
            let _ = port.thread.join();
        }
    }

    pub fn stop(self) {
        self.stopped.store(true, Ordering::SeqCst);
        for port in self.ranks.iter().chain([&self.front]) {
            if let Some(client) = &*port.client.lock().unwrap() {
                let _ = client.shutdown(Shutdown::Both);
            }
            // The port may wait for a client. This one wakes it.
            let _ = TcpStream::connect(port.address);
        }
        self.wait();
    }
}

impl Port {
    fn open(
        listener: TcpListener,
        stopped: &Arc<AtomicBool>,
        mut serve: impl FnMut(TcpStream) + Send + 'static,
    ) -> io::Result<Port> {
        let address = listener.local_addr()?;
        let client = Arc::new(Mutex::new(None));
        let (stopped, current) = (stopped.clone(), client.clone());
        let thread = std::thread::spawn(move || {
            while !stopped.load(Ordering::SeqCst) {
                let Ok((stream, _)) = listener.accept() else {
                    std::thread::sleep(Duration::from_millis(10));
                    continue;
                };
                *current.lock().unwrap() = stream.try_clone().ok();
                if !stopped.load(Ordering::SeqCst) {
                    serve(stream);
                }
                *current.lock().unwrap() = None;
            }
        });
        Ok(Port {
            address,
            client,
            thread,
        })
    }
}

fn serve_front(stream: TcpStream, addresses: &[String]) {
    if let Ok(mut link) = Link::new(stream) {
        let result = talk_front(&mut link, addresses);
        link.finish(result);
    }
}

fn talk_front(link: &mut Link, addresses: &[String]) -> Result<(), Stop> {
    let length = |_| fault("request", "length");
    loop {
        let Frame { kind, payload } = link.read()?;
        match kind {
            frame::ROUTE => {
                let rank = u32::from_le_bytes(payload[..].try_into().map_err(length)?);
                match addresses.get(rank as usize) {
                    Some(address) => link.send(frame::ADDRESS, address.as_bytes())?,
                    None => link.send_fault(&fault("rank", rank.to_string()))?,
                }
            }
            frame::BYE => {
                let received = u64::from_le_bytes(payload[..].try_into().map_err(length)?);
                link.send_goodbye(received)?;
                return Ok(());
            }
            _ => return Err(fault("state", "type").into()),
        }
    }
}

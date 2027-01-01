//! The server: one thread that reads connections between the steps of the engine.

use std::collections::HashMap;
use std::io::{self, ErrorKind, Read, Write};
use std::net::{Shutdown, SocketAddr};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use mio::net::{TcpListener, TcpStream};
use mio::{Events, Interest, Poll, Token, Waker};

use crate::api::Reply;
use crate::engine::Output;
use crate::http;
use crate::service::Service;

const LISTENER: Token = Token(0);
const WAKER: Token = Token(1);
const FIRST_CONNECTION: usize = 2;
/// How long a connection may send nothing before its request is complete.
const SILENCE: Duration = Duration::from_secs(10);
/// How long the server waits for the end of a request that it refused.
const LINGER: Duration = Duration::from_secs(1);

#[derive(Clone, Copy, PartialEq)]
enum Phase {
    Reading,
    /// The engine works on this request.
    Answering(u64),
    /// The whole answer is in `out`.
    Sending,
    /// The answer went out. What the client still sends is thrown away, since
    /// closing with unread data would destroy the answer on its way.
    Draining,
}

struct Connection {
    stream: TcpStream,
    input: Vec<u8>,
    out: Vec<u8>,
    phase: Phase,
    streaming: bool,
    /// If the client may send more than its request, or was refused before its end.
    unread: bool,
    /// When the server gives up on a client that it waits for.
    deadline: Instant,
}

/// Stops a server from another thread.
#[derive(Clone)]
pub struct Stopper {
    stop: Arc<AtomicBool>,
    waker: Arc<Waker>,
}

impl Stopper {
    pub fn stop(&self) -> io::Result<()> {
        self.stop.store(true, Ordering::Relaxed);
        self.waker.wake()
    }
}

/// A port that is open, before the service runs on it.
pub struct Server {
    poll: Poll,
    listener: TcpListener,
    stopper: Stopper,
}

impl Server {
    pub fn bind(address: SocketAddr) -> io::Result<Self> {
        let poll = Poll::new()?;
        let mut listener = TcpListener::bind(address)?;
        poll.registry()
            .register(&mut listener, LISTENER, Interest::READABLE)?;
        let waker = Arc::new(Waker::new(poll.registry(), WAKER)?);
        Ok(Self {
            poll,
            listener,
            stopper: Stopper {
                stop: Arc::default(),
                waker,
            },
        })
    }

    pub fn address(&self) -> io::Result<SocketAddr> {
        self.listener.local_addr()
    }

    pub fn stopper(&self) -> Stopper {
        self.stopper.clone()
    }

    pub fn run(self, service: Service) -> io::Result<()> {
        let mut state = State {
            poll: self.poll,
            listener: self.listener,
            service,
            connections: HashMap::new(),
            answering: HashMap::new(),
            next: FIRST_CONNECTION,
            started: Instant::now(),
            buffer: vec![0; 65_536],
        };
        let mut events = Events::with_capacity(256);
        while !self.stopper.stop.load(Ordering::Relaxed) {
            state.wait(&mut events)?;
            for event in &events {
                match event.token() {
                    LISTENER => state.accept()?,
                    WAKER => {}
                    Token(id) => state.ready(id),
                }
            }
            state.expire();
            if state.service.engine.busy() {
                state.step();
            }
        }
        Ok(())
    }
}

struct State {
    poll: Poll,
    listener: TcpListener,
    service: Service,
    connections: HashMap<usize, Connection>,
    /// The connection of each request in the engine.
    answering: HashMap<u64, usize>,
    next: usize,
    started: Instant,
    /// Room for what is read.
    buffer: Vec<u8>,
}

impl State {
    fn now(&self) -> u64 {
        self.started.elapsed().as_millis() as u64
    }

    /// Waits for something to do. With work in the engine it only looks.
    fn wait(&mut self, events: &mut Events) -> io::Result<()> {
        let timeout = if self.service.engine.busy() {
            Some(Duration::ZERO)
        } else {
            let timed = self
                .connections
                .values()
                .filter(|connection| connection.timed());
            let first = timed.map(|connection| connection.deadline).min();
            first.map(|deadline| deadline.saturating_duration_since(Instant::now()))
        };
        match self.poll.poll(events, timeout) {
            Err(error) if error.kind() != ErrorKind::Interrupted => Err(error),
            _ => Ok(()),
        }
    }

    fn accept(&mut self) -> io::Result<()> {
        loop {
            let stream = match self.listener.accept() {
                Ok((stream, _)) => stream,
                Err(error) if error.kind() == ErrorKind::WouldBlock => return Ok(()),
                // The client went away before it was accepted.
                Err(error) if error.kind() == ErrorKind::ConnectionAborted => continue,
                Err(error) => return Err(error),
            };
            let id = self.next;
            self.next += 1;
            let _ = stream.set_nodelay(true);
            let connection = Connection {
                stream,
                input: Vec::new(),
                out: Vec::new(),
                phase: Phase::Reading,
                streaming: false,
                unread: false,
                deadline: Instant::now() + SILENCE,
            };
            self.connections.insert(id, connection);
            // The request is often there already. Then a short answer needs no poll at all.
            self.ready(id);
            if let Some(connection) = self.connections.get_mut(&id) {
                let interest = Interest::READABLE | Interest::WRITABLE;
                self.poll
                    .registry()
                    .register(&mut connection.stream, Token(id), interest)?;
            }
        }
    }

    /// Goes on with a connection that can be read or written.
    fn ready(&mut self, id: usize) {
        let Some(connection) = self.connections.get_mut(&id) else {
            return;
        };
        if connection.timed() {
            let open = connection.read(&mut self.buffer);
            if connection.phase == Phase::Reading {
                self.handle_input(id);
            }
            // Without an answer to give, the end of the input is the end.
            if !open && self.connections[&id].timed() {
                self.connections.remove(&id);
            }
        }
        self.send(id);
    }

    fn handle_input(&mut self, id: usize) {
        let now = self.now();
        let Some(connection) = self.connections.get_mut(&id) else {
            return;
        };
        let reply = match http::parse_request(&connection.input) {
            Ok(None) => return,
            Ok(Some(request)) => {
                let (number, reply) =
                    self.service
                        .request(request.method, request.target, request.body, now);
                if reply.is_none() {
                    connection.phase = Phase::Answering(number);
                    self.answering.insert(number, id);
                }
                reply
            }
            Err(error) => Some(self.service.refuse(error)),
        };
        connection.unread = reply.as_ref().is_some_and(|reply| reply.status != 200);
        connection.input = Vec::new();
        if let Some(reply) = reply {
            connection.answer(&reply);
        }
    }

    /// Runs one step and sends what it lets out.
    fn step(&mut self) {
        let now = self.now();
        for (number, output) in self.service.step(now) {
            let Some(&id) = self.answering.get(&number) else {
                continue;
            };
            let Some(connection) = self.connections.get_mut(&id) else {
                continue;
            };
            let done = match output {
                Output::Plain(body) => {
                    connection.answer(&Reply::json(200, body));
                    true
                }
                Output::Events { events, done } => {
                    if !connection.streaming {
                        connection.streaming = true;
                        connection
                            .out
                            .extend_from_slice(http::STREAM_HEAD.as_bytes());
                    }
                    http::write_events(&mut connection.out, &events);
                    if done {
                        connection
                            .out
                            .extend_from_slice(http::LAST_CHUNK.as_bytes());
                        connection.phase = Phase::Sending;
                    }
                    done
                }
            };
            if done {
                self.answering.remove(&number);
            }
            self.send(id);
        }
    }

    /// Writes what is ready and closes the connection when all is done.
    fn send(&mut self, id: usize) {
        let Some(connection) = self.connections.get_mut(&id) else {
            return;
        };
        let open = connection.write(&mut self.buffer);
        let phase = connection.phase;
        if !open {
            self.connections.remove(&id);
            if let Phase::Answering(number) = phase {
                self.answering.remove(&number);
                let _ = self.service.engine.cancel(number);
            }
        }
    }

    /// Closes the connections whose time is over.
    fn expire(&mut self) {
        let now = Instant::now();
        self.connections
            .retain(|_, connection| !connection.timed() || connection.deadline > now);
    }
}

impl Connection {
    /// If the server waits for the client and not the other way round.
    fn timed(&self) -> bool {
        matches!(self.phase, Phase::Reading | Phase::Draining)
    }

    /// Reads all that is there. False if no more will come.
    fn read(&mut self, buffer: &mut [u8]) -> bool {
        loop {
            match self.stream.read(buffer) {
                Ok(0) => return false,
                Ok(size) if self.phase == Phase::Reading => {
                    self.input.extend_from_slice(&buffer[..size]);
                    self.deadline = Instant::now() + SILENCE;
                }
                Ok(_) => self.unread = true,
                Err(error) if error.kind() == ErrorKind::WouldBlock => return true,
                Err(error) if error.kind() == ErrorKind::Interrupted => {}
                Err(_) => return false,
            }
        }
    }

    fn answer(&mut self, reply: &Reply) {
        http::write_reply(&mut self.out, reply);
        self.phase = Phase::Sending;
    }

    /// Writes what the socket takes. False if the connection is finished.
    fn write(&mut self, buffer: &mut [u8]) -> bool {
        let mut sent = 0;
        while sent < self.out.len() {
            match self.stream.write(&self.out[sent..]) {
                Ok(size) => sent += size,
                Err(error) if error.kind() == ErrorKind::WouldBlock => break,
                Err(error) if error.kind() == ErrorKind::Interrupted => {}
                Err(_) => return false,
            }
        }
        self.out.drain(..sent);
        if self.phase == Phase::Sending && self.out.is_empty() {
            self.phase = Phase::Draining;
            self.deadline = Instant::now() + LINGER;
            // A client that said all it had to say needs no farewell.
            return self.read(buffer)
                && self.unread
                && self.stream.shutdown(Shutdown::Write).is_ok();
        }
        true
    }
}

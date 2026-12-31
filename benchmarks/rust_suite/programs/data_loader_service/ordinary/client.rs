//! The client's end of a connection.

use std::io::{self, BufReader, Write};
use std::net::{SocketAddr, TcpStream};

use crate::frame::{self, Frame};
use crate::json::write_text;

pub struct Client {
    reader: BufReader<TcpStream>,
}

impl Client {
    pub fn connect(address: SocketAddr) -> io::Result<Client> {
        let stream = TcpStream::connect(address)?;
        stream.set_nodelay(true)?;
        Ok(Client {
            reader: BufReader::with_capacity(1 << 16, stream),
        })
    }

    /// Sends bytes. A connection that has ended shows when an answer is read.
    pub fn send_raw(&mut self, bytes: &[u8]) {
        let _ = self.reader.get_mut().write_all(bytes);
    }

    pub fn send(&mut self, kind: u8, payload: &[u8]) {
        self.send_raw(&frame::encode(kind, payload));
    }

    /// Sends a `hello`. `start` is JSON text.
    pub fn hello(&mut self, name: &str, rank: usize, start: &[u8]) {
        let mut payload = String::from("{\"client\":");
        write_text(name, &mut payload);
        payload += &format!(",\"rank\":{rank},\"start\":");
        self.send(frame::HELLO, &[payload.as_bytes(), start, b"}"].concat());
    }

    pub fn next(&mut self, count: u32, received: u64) {
        self.send(frame::NEXT, &frame::next_payload(count, received));
    }

    /// The next frame, or nothing if the connection has ended.
    pub fn read(&mut self) -> Option<Frame> {
        frame::read(&mut self.reader).ok()
    }
}

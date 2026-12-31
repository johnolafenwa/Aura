//! The client's end of a connection.

use std::io::{self, BufReader, Write};
use std::net::{SocketAddr, TcpStream};

use crate::frame::{self, Frame};
use crate::json::write_text;

pub struct Client {
    reader: BufReader<TcpStream>,
    out: Vec<u8>,
}

impl Client {
    pub fn connect(address: SocketAddr) -> io::Result<Client> {
        let stream = TcpStream::connect(address)?;
        stream.set_nodelay(true)?;
        Ok(Client {
            reader: BufReader::with_capacity(1 << 17, stream),
            out: Vec::new(),
        })
    }

    /// Sends bytes. A connection that has ended shows when an answer is read.
    pub fn send_raw(&mut self, bytes: &[u8]) {
        let _ = self.reader.get_mut().write_all(bytes);
    }

    pub fn send(&mut self, kind: u8, payload: &[u8]) {
        self.queue(kind, payload);
        self.flush();
    }

    /// Sends a frame at the latest when the client waits for an answer.
    pub fn queue(&mut self, kind: u8, payload: &[u8]) {
        frame::write(kind, payload, &mut self.out);
    }

    fn flush(&mut self) {
        if !self.out.is_empty() {
            let _ = self.reader.get_mut().write_all(&self.out);
            self.out.clear();
        }
    }

    /// Sends a `hello`. `start` is JSON text.
    pub fn hello(&mut self, name: &str, rank: usize, start: &[u8]) {
        let mut payload = b"{\"client\":".to_vec();
        write_text(name, &mut payload);
        payload.extend_from_slice(format!(",\"rank\":{rank},\"start\":").as_bytes());
        payload.extend_from_slice(start);
        payload.push(b'}');
        self.send(frame::HELLO, &payload);
    }

    pub fn next(&mut self, count: u32, received: u64) {
        self.send(frame::NEXT, &frame::next_payload(count, received));
    }

    /// The next frame, or nothing if the connection has ended.
    pub fn read(&mut self) -> Option<Frame> {
        if !frame::is_buffered(&self.reader) {
            self.flush();
        }
        frame::read(&mut self.reader).ok()
    }
}

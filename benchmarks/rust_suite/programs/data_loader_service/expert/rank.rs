//! The address of a rank: hands out its batches to one client after the other.

use std::collections::VecDeque;
use std::io;
use std::net::TcpStream;
use std::sync::Arc;

use crate::fault::{fault, Fault, Result};
use crate::feed::Feed;
use crate::frame::{self, Frame};
use crate::json::{self, object, Value};
use crate::position::Position;
use crate::service::{Link, Stop};
use crate::settings::Config;
use crate::stats;

const WINDOW: u64 = 64;

pub struct Rank {
    config: Arc<Config>,
    rank: usize,
    /// The positions before the batches from `committed` to `sent`.
    positions: VecDeque<Position>,
}

impl Rank {
    pub fn new(config: Arc<Config>, rank: usize) -> Rank {
        let start = Position::start(&config, rank);
        Rank {
            config,
            rank,
            positions: VecDeque::from([start]),
        }
    }

    /// Serves one client until it leaves.
    pub fn serve(&mut self, stream: TcpStream) {
        if let Ok(mut link) = Link::new(stream) {
            let result = self.talk(&mut link);
            link.finish(result);
        }
    }

    fn talk(&mut self, link: &mut Link) -> std::result::Result<(), Stop> {
        let hello = link.read()?;
        if hello.kind != frame::HELLO {
            return Err(fault("state", "hello").into());
        }
        let start = self.start(&hello.payload)?;
        self.positions = VecDeque::from([start.clone()]);
        link.send(frame::WELCOME, self.welcome(start.batch).as_bytes())?;
        let mut feed = Feed::start(&self.config, self.rank, start);
        loop {
            let Frame { kind, payload } = link.read()?;
            match kind {
                frame::HELLO => return Err(fault("state", "hello").into()),
                frame::NEXT => {
                    let (count, received) = fields::<4>(&payload)?;
                    self.next(link, &mut feed, count, received)?;
                }
                frame::POSITION => {
                    let (_, batch) = fields::<0>(&payload)?;
                    match self.position(batch) {
                        Some(position) => {
                            link.send(
                                frame::POSITION_IS,
                                position.to_json(&self.config, self.rank).as_bytes(),
                            )?;
                        }
                        None => link.send_fault(&fault("flow", "batch"))?,
                    }
                }
                frame::STATS => {
                    if !payload.is_empty() {
                        return Err(fault("request", "length").into());
                    }
                    link.send(
                        frame::STATS_ARE,
                        stats::to_json(feed.position(), &self.config).as_bytes(),
                    )?;
                }
                frame::BYE => {
                    let (_, received) = fields::<0>(&payload)?;
                    if self.commit(received) {
                        link.send_goodbye(received)?;
                        return Ok(());
                    }
                    link.send_fault(&fault("flow", "received"))?;
                }
                _ => return Err(fault("state", "type").into()),
            }
        }
    }

    /// Where a `hello` wants to start.
    fn start(&self, hello: &[u8]) -> Result<Position> {
        let bad = || fault("request", "hello");
        let fields = json::parse_object(hello).ok_or_else(bad)?;
        fields.get("client").and_then(Value::text).ok_or_else(bad)?;
        let rank = fields.get("rank").and_then(Value::whole).ok_or_else(bad)?;
        let start = fields.get("start").ok_or_else(bad)?;
        let known = matches!(start, Value::Object(_))
            || matches!(start.text(), Some("begin" | "committed"));
        if !known {
            return Err(bad());
        }
        if rank != self.rank as i64 {
            return Err(fault("rank", rank.to_string()));
        }
        match start.text() {
            Some("begin") => Ok(Position::start(&self.config, self.rank)),
            Some(_) => Ok(self.positions[0].clone()),
            None => Position::from_value(start, &self.config, self.rank),
        }
    }

    fn welcome(&self, batch: u64) -> String {
        let Config {
            settings,
            vocabulary,
            fingerprint,
            ..
        } = &*self.config;
        object([
            ("batch", batch.into()),
            ("end", (vocabulary.len() + 1).into()),
            ("fingerprint", fingerprint.as_str().into()),
            ("padding", vocabulary.len().into()),
            ("rank", self.rank.into()),
            ("ranks", settings.ranks.into()),
            ("rows", settings.batch.into()),
            ("sequence", settings.sequence.into()),
            ("vocabulary", (vocabulary.len() + 2).into()),
            ("workers", settings.workers.into()),
        ])
        .to_json()
    }

    fn committed(&self) -> u64 {
        self.positions[0].batch
    }

    fn sent(&self) -> u64 {
        self.positions[self.positions.len() - 1].batch
    }

    fn position(&self, batch: u64) -> Option<&Position> {
        let place = batch.checked_sub(self.committed())?;
        self.positions.get(usize::try_from(place).ok()?)
    }

    /// The client is done with the batches before `received`, if it can be.
    fn commit(&mut self, received: u64) -> bool {
        let known = self.position(received).is_some();
        if known {
            self.positions
                .drain(..(received - self.committed()) as usize);
        }
        known
    }

    fn next(
        &mut self,
        link: &mut Link,
        feed: &mut Feed,
        count: u32,
        received: u64,
    ) -> io::Result<()> {
        if self.position(received).is_none() {
            return link.send_fault(&fault("flow", "received"));
        }
        if count == 0 || self.sent() - received + u64::from(count) > WINDOW {
            return link.send_fault(&fault("flow", "window"));
        }
        self.commit(received);
        for _ in 0..count {
            match feed.next(|| link.flush())? {
                Ok(Some(frame)) => {
                    link.send_frame(&frame)?;
                    self.positions.push_back(feed.position().clone());
                }
                Ok(None) => {
                    let end = object([("batches", self.sent().into())]).to_json();
                    return link.send(frame::END, end.as_bytes());
                }
                Err(fault) => return link.send_fault(&fault),
            }
        }
        Ok(())
    }
}

/// A payload of `N` bytes, 0 or 4, and 8 bytes, as two numbers.
fn fields<const N: usize>(payload: &[u8]) -> std::result::Result<(u32, u64), Fault> {
    if payload.len() != N + 8 {
        return Err(fault("request", "length"));
    }
    let (first, second) = payload.split_at(N);
    let count = first.try_into().map_or(0, u32::from_le_bytes);
    Ok((count, u64::from_le_bytes(second.try_into().unwrap())))
}

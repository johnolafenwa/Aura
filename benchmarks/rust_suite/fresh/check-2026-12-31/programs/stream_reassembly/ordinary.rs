// Put packets of many connections back in order and read their messages. See ../../SPEC.md.
use std::collections::HashMap;

const CONNECTIONS: usize = 64;
const MOD: i64 = 1000000007;

struct Rng {
    state: i64,
}

impl Rng {
    fn next(&mut self) -> usize {
        self.state = self.state * 48271 % 2147483647;
        self.state as usize
    }
}

#[derive(Clone)]
struct Packet {
    source: String,
    target: String,
    sequence: usize,
    payload: Vec<u8>,
    end: bool,
}

struct Segment {
    sequence: usize,
    payload: Vec<u8>,
}

struct Connection {
    expected: usize,
    early: Vec<Segment>,
    received: Vec<u8>,
}

#[derive(Default)]
struct Totals {
    messages: i64,
    message_bytes: usize,
    duplicate_bytes: usize,
    early_segments: i64,
    closed: i64,
    held: usize,
    most_held: usize,
    checksum: i64,
}

#[derive(Default)]
struct Receiver {
    connections: HashMap<(String, String), Connection>,
    totals: Totals,
}

impl Receiver {
    fn accept(&mut self, packet: Packet) {
        let key = (packet.source, packet.target);
        if !self.connections.contains_key(&key) {
            self.connections.insert(key.clone(), Connection { expected: 0, early: Vec::new(), received: Vec::new() });
        }
        let connection = self.connections.get_mut(&key).unwrap();
        let segment = Segment { sequence: packet.sequence, payload: packet.payload };
        if segment.sequence > connection.expected {
            hold(connection, segment, &mut self.totals);
            return;
        }
        append(connection, segment, &mut self.totals);
        while !connection.early.is_empty() && connection.early[0].sequence <= connection.expected {
            let next_segment = connection.early.remove(0);
            self.totals.held -= next_segment.payload.len();
            append(connection, next_segment, &mut self.totals);
        }
        read_messages(connection, &mut self.totals);
        if packet.end {
            self.connections.remove(&key);
            self.totals.closed += 1;
        }
    }
}

fn hold(connection: &mut Connection, segment: Segment, totals: &mut Totals) {
    totals.early_segments += 1;
    totals.held += segment.payload.len();
    totals.most_held = totals.most_held.max(totals.held);
    let mut place = connection.early.len();
    while place > 0 && connection.early[place - 1].sequence > segment.sequence {
        place -= 1;
    }
    connection.early.insert(place, segment);
}

fn append(connection: &mut Connection, segment: Segment, totals: &mut Totals) {
    // Keep only the bytes that are new.
    let known = connection.expected - segment.sequence;
    if known >= segment.payload.len() {
        totals.duplicate_bytes += segment.payload.len();
        return;
    }
    totals.duplicate_bytes += known;
    connection.expected += segment.payload.len() - known;
    connection.received.extend_from_slice(&segment.payload[known..]);
}

fn read_messages(connection: &mut Connection, totals: &mut Totals) {
    let mut at = 0;
    let available = connection.received.len();
    while available - at >= 2 {
        let length = connection.received[at] as usize * 256 + connection.received[at + 1] as usize;
        if available - at - 2 < length {
            break;
        }
        let message = connection.received[at + 2..at + 2 + length].to_vec();
        at += 2 + length;
        totals.messages += 1;
        totals.message_bytes += length;
        let mut total = 0;
        for byte in &message {
            total += *byte as i64;
        }
        totals.checksum = (totals.checksum * 31 + total + length as i64) % MOD;
    }
    if at > 0 {
        connection.received = connection.received[at..].to_vec();
    }
}

fn make_stream(rng: &mut Rng) -> Vec<u8> {
    let mut stream = Vec::new();
    for _ in 0..20 + rng.next() % 30 {
        let length = 20 + rng.next() % 600;
        stream.push((length / 256) as u8);
        stream.push((length % 256) as u8);
        for _ in 0..length {
            stream.push((rng.next() % 256) as u8);
        }
    }
    stream
}

fn make_session(rng: &mut Rng, number: usize) -> Vec<Packet> {
    // The packets of one connection in the order they arrive, last one first.
    let source = format!("10.0.{}.{}:{}", number / 8, number % 8, 40000 + number);
    let stream = make_stream(rng);
    let mut packets = Vec::new();
    let mut start = 0;
    while start < stream.len() {
        let end = stream.len().min(start + 100 + rng.next() % 900);
        // One packet in five repeats some bytes that were already sent.
        let mut first = start;
        if rng.next() % 5 == 0 {
            first = start.saturating_sub(rng.next() % 200);
        }
        let packet = Packet {
            source: source.clone(),
            target: "10.1.0.1:443".to_string(),
            sequence: first,
            payload: stream[first..end].to_vec(),
            end: end == stream.len(),
        };
        if !packet.end && rng.next() % 12 == 0 {
            packets.push(packet.clone());
        }
        packets.push(packet);
        start = end;
    }
    for i in 0..packets.len() - 1 {
        let other = (packets.len() - 2).min(i + rng.next() % 6);
        if rng.next() % 3 == 0 {
            packets.swap(i, other);
        }
    }
    packets.reverse();
    packets
}

fn main() {
    let count: i64 = std::env::args().nth(1).and_then(|text| text.parse().ok()).expect("usage: stream_reassembly <packets>");
    let mut rng = Rng { state: 6007 };
    let mut sessions: Vec<Vec<Packet>> = (0..CONNECTIONS).map(|number| make_session(&mut rng, number)).collect();
    let mut receiver = Receiver::default();
    for _ in 0..count {
        let number = rng.next() % CONNECTIONS;
        receiver.accept(sessions[number].pop().unwrap());
        if sessions[number].is_empty() {
            sessions[number] = make_session(&mut rng, number);
        }
    }
    let found = &receiver.totals;
    println!(
        "stream_reassembly packets={count} messages={} message_bytes={} duplicate_bytes={} early={} closed={} most_held={} checksum={}",
        found.messages, found.message_bytes, found.duplicate_bytes, found.early_segments, found.closed, found.most_held, found.checksum
    );
}

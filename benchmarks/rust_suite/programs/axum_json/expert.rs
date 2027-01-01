//! A small JSON service over HTTP with axum: clients post items, read them back and
//! ask for totals on connections that stay open. The service keeps each item's JSON
//! and answers with it, splits the store over locks, reads names in place, and turns
//! Nagle's algorithm off. The clients are those of the ordinary version.
use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::http::{header, HeaderName, HeaderValue, StatusCode};
use axum::routing::{get, post};
use axum::serve::ListenerExt;
use axum::{Json, Router};
use hashbrown::HashMap;
use serde::{Deserialize, Serialize};
use std::borrow::Cow;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::Instant;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream};

const SHARDS: usize = 16;

#[derive(Deserialize, Serialize)]
struct Item {
    id: i64,
    name: String,
    price: i64,
    tags: Vec<String>,
}

/// An item whose text stays in the request.
#[derive(Deserialize, Serialize)]
struct Posted<'a> {
    id: i64,
    #[serde(borrow)]
    name: Cow<'a, str>,
    price: i64,
    #[serde(borrow)]
    tags: Vec<Cow<'a, str>>,
}

#[derive(Serialize)]
struct Created {
    id: i64,
    ok: bool,
}

#[derive(Serialize)]
struct Stats {
    count: usize,
    total: i64,
}

#[derive(Default)]
struct Items {
    items: HashMap<i64, Bytes>,
    total: i64,
}

type Store = Arc<[Mutex<Items>; SHARDS]>;
type Answer = (StatusCode, [(HeaderName, HeaderValue); 1], Bytes);

fn answer(status: StatusCode, body: Bytes) -> Answer {
    (
        status,
        [(
            header::CONTENT_TYPE,
            HeaderValue::from_static("application/json"),
        )],
        body,
    )
}

fn shard(store: &Store, id: i64) -> &Mutex<Items> {
    // Ids of one client share their high part.
    &store[(id / 2 + id / 1000000) as usize % SHARDS]
}

async fn create(State(store): State<Store>, body: Bytes) -> Answer {
    let Ok(item) = serde_json::from_slice::<Posted>(&body) else {
        return answer(
            StatusCode::BAD_REQUEST,
            Bytes::from_static(b"{\"error\":\"bad item\"}"),
        );
    };
    let json = Bytes::from(serde_json::to_vec(&item).unwrap());
    let mut items = shard(&store, item.id).lock().unwrap();
    items.total += item.price;
    items.items.insert(item.id, json);
    drop(items);
    let created = serde_json::to_vec(&Created {
        id: item.id,
        ok: true,
    })
    .unwrap();
    answer(StatusCode::CREATED, created.into())
}

async fn read(State(store): State<Store>, Path(id): Path<i64>) -> Answer {
    match shard(&store, id).lock().unwrap().items.get(&id) {
        Some(json) => answer(StatusCode::OK, json.clone()),
        None => answer(
            StatusCode::NOT_FOUND,
            Bytes::from_static(b"{\"error\":\"not found\"}"),
        ),
    }
}

async fn stats(State(store): State<Store>) -> Json<Stats> {
    let mut stats = Stats { count: 0, total: 0 };
    for items in store.iter() {
        let items = items.lock().unwrap();
        stats.count += items.items.len();
        stats.total += items.total;
    }
    Json(stats)
}

struct Summary {
    statuses: usize,
    prices: i64,
    bytes: usize,
    times: Vec<u64>,
}

/// Reads one response and returns its status and body.
async fn receive(
    stream: &mut BufReader<TcpStream>,
    line: &mut String,
) -> std::io::Result<(usize, Vec<u8>)> {
    line.clear();
    stream.read_line(line).await?;
    let status = line.split(' ').nth(1).unwrap().parse().unwrap();
    let mut length = 0;
    loop {
        line.clear();
        stream.read_line(line).await?;
        let Some((name, value)) = line.trim_end().split_once(':') else {
            break;
        };
        if name.eq_ignore_ascii_case("content-length") {
            length = value.trim().parse().unwrap();
        }
    }
    let mut body = vec![0; length];
    stream.read_exact(&mut body).await?;
    Ok((status, body))
}

async fn call(
    stream: &mut BufReader<TcpStream>,
    line: &mut String,
    method: &str,
    path: &str,
    body: &str,
) -> std::io::Result<(usize, Vec<u8>)> {
    let request = format!(
        "{method} {path} HTTP/1.1\r\nhost: localhost\r\ncontent-type: application/json\r\ncontent-length: {}\r\n\r\n{body}",
        body.len()
    );
    stream.get_mut().write_all(request.as_bytes()).await?;
    receive(stream, line).await
}

/// Posts an item, reads an earlier one, and now and then asks for one that does
/// not exist.
async fn talk(address: SocketAddr, client: i64, count: i64) -> std::io::Result<Summary> {
    let mut stream = BufReader::new(TcpStream::connect(address).await?);
    stream.get_ref().set_nodelay(true)?;
    let mut line = String::new();
    let mut summary = Summary {
        statuses: 0,
        prices: 0,
        bytes: 0,
        times: Vec::new(),
    };
    let first = client * 1000000;
    for i in 0..count {
        let started = Instant::now();
        let (status, body) = if i % 2 == 0 {
            let item = Item {
                id: first + i,
                name: format!("item number {i}"),
                price: i * 7919 % 10000,
                tags: vec!["new".to_string(), format!("group-{}", i % 7)],
            };
            let body = serde_json::to_string(&item).unwrap();
            call(&mut stream, &mut line, "POST", "/items", &body).await?
        } else if i % 10 == 9 {
            call(
                &mut stream,
                &mut line,
                "GET",
                &format!("/items/{}", first + i),
                "",
            )
            .await?
        } else {
            let path = format!("/items/{}", first + i / 2 / 2 * 2);
            let reply = call(&mut stream, &mut line, "GET", &path, "").await?;
            summary.prices += serde_json::from_slice::<Item>(&reply.1).unwrap().price;
            reply
        };
        summary.times.push(started.elapsed().as_micros() as u64);
        summary.statuses += status;
        summary.bytes += body.len();
    }
    Ok(summary)
}

/// Prints the middle, 99th and worst response times to standard error.
fn print_latency(mut times: Vec<u64>) {
    times.sort_unstable();
    let n = times.len();
    eprintln!(
        "latency_us p50={} p99={} max={}",
        times[n / 2],
        times[n * 99 / 100],
        times[n - 1]
    );
}

async fn run(clients: i64, count: i64) -> std::io::Result<()> {
    let store = Store::default();
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let address = listener.local_addr()?;
    let app = Router::new()
        .route("/items", post(create))
        .route("/items/{id}", get(read))
        .route("/stats", get(stats))
        .with_state(store.clone());
    let listener = listener.tap_io(|stream| stream.set_nodelay(true).unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let tasks: Vec<_> = (0..clients)
        .map(|client| tokio::spawn(talk(address, client, count)))
        .collect();
    let mut total = Summary {
        statuses: 0,
        prices: 0,
        bytes: 0,
        times: Vec::new(),
    };
    for task in tasks {
        let summary = task.await.unwrap()?;
        total.statuses += summary.statuses;
        total.prices += summary.prices;
        total.bytes += summary.bytes;
        total.times.extend(summary.times);
    }
    print_latency(total.times);
    let Json(stats) = stats(State(store)).await;
    println!(
        "axum_json clients={clients} requests={} statuses={} prices={} bytes={} stats={}",
        clients * count,
        total.statuses,
        total.prices,
        total.bytes,
        serde_json::to_string(&stats).unwrap()
    );
    Ok(())
}

#[tokio::main]
async fn main() -> std::io::Result<()> {
    let clients = std::env::args().nth(1).unwrap().parse().unwrap();
    let count = std::env::args().nth(2).unwrap().parse().unwrap();
    tokio::spawn(run(clients, count)).await.unwrap()
}

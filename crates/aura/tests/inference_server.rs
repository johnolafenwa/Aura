//! Talks to the inference package's server over HTTP, with its stand-in
//! model. The docs workflow proves the package and runs its own tests.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::Duration;

fn package() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/packages/inference")
}

/// Builds a program of the package with every check in it.
fn build(name: &str, source: &Path) -> PathBuf {
    let binary = std::env::temp_dir().join(format!(
        "aura-inference-{name}-{}{}",
        std::process::id(),
        std::env::consts::EXE_SUFFIX
    ));
    let built = Command::new(env!("CARGO_BIN_EXE_aura"))
        .args(["build", "--no-verify", "-o"])
        .arg(&binary)
        .arg(source)
        .output()
        .expect("build the program");
    assert!(
        built.status.success(),
        "{}",
        String::from_utf8_lossy(&built.stderr)
    );
    binary
}

struct Server {
    child: Child,
    address: String,
    binary: PathBuf,
}

impl Server {
    fn start() -> Self {
        let binary = build("server", &package().join("src/main.au"));
        // Few pages and few rows, so that the build with every check in it
        // is quick enough, and requests have to wait for each other.
        let mut child = Command::new(&binary)
            .args(["serve", "--stand-in", "--port", "0", "--max-requests", "4"])
            .args(["--pages", "40", "--context", "256", "--step-ms", "1"])
            .stdout(Stdio::piped())
            .spawn()
            .expect("start the server");
        let mut line = String::new();
        BufReader::new(child.stdout.take().expect("a pipe"))
            .read_line(&mut line)
            .expect("read the address");
        let address = line
            .trim()
            .strip_prefix("listening on http://")
            .unwrap_or_else(|| panic!("unexpected first line `{line}`"))
            .to_string();
        let server = Self {
            child,
            address,
            binary,
        };
        for _ in 0..200 {
            if server.get("/health").0 == 200 {
                return server;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        panic!("the server never became ready");
    }

    fn ask(&self, method: &str, path: &str, body: &str) -> (u16, String) {
        let mut stream = TcpStream::connect(&self.address).expect("connect");
        stream
            .set_read_timeout(Some(Duration::from_secs(60)))
            .expect("set a timeout");
        write!(
            stream,
            "{method} {path} HTTP/1.1\r\nHost: test\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        )
        .expect("send");
        let mut answer = String::new();
        stream.read_to_string(&mut answer).expect("read the answer");
        let status = answer[9..12].parse().expect("a status");
        let (head, rest) = answer.split_once("\r\n\r\n").expect("a body");
        let head = head.to_ascii_lowercase();
        if !head.contains("transfer-encoding: chunked") {
            return (status, rest.to_string());
        }
        let mut text = String::new();
        let mut rest = rest;
        while let Some((size, after)) = rest.split_once("\r\n") {
            let size = usize::from_str_radix(size, 16).expect("a chunk size");
            if size == 0 {
                return (status, text);
            }
            text.push_str(&after[..size]);
            rest = &after[size + 2..];
        }
        panic!("the answer ended early: {answer}");
    }

    fn get(&self, path: &str) -> (u16, String) {
        self.ask("GET", path, "")
    }

    fn post(&self, path: &str, body: &str) -> (u16, String) {
        self.ask("POST", path, body)
    }

    /// The text of a completion that is not streamed.
    fn complete(&self, body: &str) -> String {
        let (status, answer) = self.post("/v1/completions", body);
        assert_eq!(status, 200, "{answer}");
        field(&answer, "text")
    }

    fn metric(&self, name: &str) -> i64 {
        let (_, text) = self.get("/metrics");
        text.lines()
            .find_map(|line| line.strip_prefix(name)?.trim().parse().ok())
            .unwrap_or_else(|| panic!("no metric {name} in {text}"))
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = std::fs::remove_file(&self.binary);
    }
}

/// A text field of an answer. The stand-in writes only letters.
fn field(answer: &str, name: &str) -> String {
    let start = format!("\"{name}\":\"");
    let at = answer
        .find(&start)
        .unwrap_or_else(|| panic!("no {name} in {answer}"))
        + start.len();
    answer[at..at + answer[at..].find('"').expect("an end")].to_string()
}

fn count(answer: &str, name: &str) -> i64 {
    let start = format!("\"{name}\":");
    let at = answer
        .rfind(&start)
        .unwrap_or_else(|| panic!("no {name} in {answer}"))
        + start.len();
    answer[at..]
        .chars()
        .take_while(char::is_ascii_digit)
        .collect::<String>()
        .parse()
        .expect("a number")
}

#[test]
fn the_scheduler_gives_each_request_its_own_answer() {
    let copy = std::env::temp_dir().join(format!("aura-inference-package-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&copy);
    for folder in ["", "src", "src/text"] {
        std::fs::create_dir_all(copy.join(folder)).expect("a folder");
        for file in std::fs::read_dir(package().join(folder)).expect("the package") {
            let file = file.expect("a file").path();
            if file.is_file() {
                let name = file.file_name().expect("a name");
                std::fs::copy(&file, copy.join(folder).join(name)).expect("copy a file");
            }
        }
    }
    let source = copy.join("src/check_schedule.au");
    std::fs::write(&source, include_str!("fixtures/inference_schedule.au")).expect("the program");
    let binary = build("schedule", &source);
    let ran = Command::new(&binary).output().expect("run the program");
    let _ = std::fs::remove_file(&binary);
    let _ = std::fs::remove_dir_all(&copy);
    let printed = String::from_utf8_lossy(&ran.stdout);
    assert_eq!(
        printed.trim(),
        "every answer is right",
        "{}",
        String::from_utf8_lossy(&ran.stderr)
    );
}

#[test]
fn the_server_answers_completions_and_chats() {
    let server = Server::start();
    let greedy = |prompt: &str, more: &str| {
        format!(
            r#"{{"prompt":"{prompt}","max_tokens":20,"temperature":0,"ignore_eos":true{more}}}"#
        )
    };

    // The same text comes back whole, in pieces, and from many at once.
    let whole = server.complete(&greedy("hello there", ""));
    assert_eq!(whole.len(), 20);
    let (status, events) = server.post(
        "/v1/completions",
        &greedy(
            "hello there",
            r#","stream":true,"stream_options":{"include_usage":true}"#,
        ),
    );
    assert_eq!(status, 200);
    let events: Vec<&str> = events
        .split_terminator("\n\n")
        .map(|event| event.strip_prefix("data: ").expect("an event"))
        .collect();
    assert_eq!(events.len(), 22, "{events:?}");
    let pieces: String = events[..20]
        .iter()
        .map(|event| field(event, "text"))
        .collect();
    assert_eq!(pieces, whole);
    assert_eq!(field(events[19], "finish_reason"), "length");
    assert_eq!(count(events[20], "prompt_tokens"), 11);
    assert_eq!(count(events[20], "completion_tokens"), 20);
    assert_eq!(events[21], "[DONE]");

    // More requests than rows, each long enough to run out of pages.
    let prompts: Vec<String> = (0..12)
        .map(|k| {
            format!(
                "{}{}",
                "the same opening for all of them, ".repeat(3),
                "x".repeat(k)
            )
        })
        .collect();
    let alone: Vec<String> = prompts
        .iter()
        .map(|prompt| server.complete(&greedy(prompt, "")))
        .collect();
    std::thread::scope(|scope| {
        let together: Vec<_> = prompts
            .iter()
            .map(|prompt| scope.spawn(|| server.complete(&greedy(prompt, ""))))
            .collect();
        for (alone, together) in alone.iter().zip(together) {
            assert_eq!(&together.join().expect("an answer"), alone);
        }
    });
    assert!(server.metric("aura_prompt_tokens_shared_total") > 0);

    // A stop text ends the answer before it.
    let stop = &whole[5..8];
    let (_, stopped) = server.post(
        "/v1/completions",
        &greedy("hello there", &format!(r#","stop":["{stop}"]"#)),
    );
    let cut = whole.find(stop).expect("the stop text");
    assert_eq!(field(&stopped, "text"), whole[..cut]);
    assert_eq!(field(&stopped, "finish_reason"), "stop");

    let (status, chat) = server.post(
        "/v1/chat/completions",
        r#"{"messages":[{"role":"user","content":"hi"}],"max_tokens":3,"ignore_eos":true}"#,
    );
    assert_eq!(status, 200, "{chat}");
    assert_eq!(field(&chat, "role"), "assistant");
    assert_eq!(field(&chat, "content").len(), 3);

    // Wrong requests say what is wrong, and the server goes on.
    for (path, body, status, reason) in [
        ("/v1/completions", "{", 400, "not a JSON object"),
        ("/v1/completions", "{}", 400, "prompt must be"),
        (
            "/v1/completions",
            r#"{"prompt":""}"#,
            400,
            "prompt is empty",
        ),
        (
            "/v1/completions",
            r#"{"prompt":[999]}"#,
            400,
            "unknown token",
        ),
        (
            "/v1/completions",
            r#"{"prompt":"a","temperature":3}"#,
            400,
            "between",
        ),
        (
            "/v1/completions",
            r#"{"prompt":"a","n":2}"#,
            400,
            "n must be",
        ),
        (
            "/v1/chat/completions",
            r#"{"messages":[]}"#,
            400,
            "messages is empty",
        ),
        ("/v1/unknown", "{}", 404, "no such address"),
    ] {
        let answer = server.post(path, body);
        assert_eq!(answer.0, status, "{body}: {}", answer.1);
        assert!(answer.1.contains(reason), "{body}: {}", answer.1);
    }
    let long = "a".repeat(300);
    assert_eq!(server.post("/v1/completions", &greedy(&long, "")).0, 400);

    // A client that goes away frees its place.
    {
        let mut stream = TcpStream::connect(&server.address).expect("connect");
        let body = r#"{"prompt":"bye","max_tokens":200,"ignore_eos":true,"stream":true}"#;
        write!(
            stream,
            "POST /v1/completions HTTP/1.1\r\nHost: test\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        )
        .expect("send");
        let mut first = [0; 64];
        assert!(stream.read(&mut first).expect("read the start") > 0);
    }
    for _ in 0..200 {
        if server.metric("aura_requests_running") == 0 {
            return;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    panic!("a request still runs");
}

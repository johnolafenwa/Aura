//! Serves requests in turn from a deque of objects.
use std::collections::VecDeque;

struct Request {
    name: String,
    left: i64,
}

pub fn run(args: &[String]) {
    let n: i64 = args[0].parse().unwrap();
    let mut waiting = VecDeque::new();
    let mut turns = 0;
    let mut done = 0;
    let mut letters = 0;
    for i in 0..n {
        waiting.push_back(Request {
            name: format!("r{i}"),
            left: i % 4 + 1,
        });
        if waiting.len() >= 32 {
            while let Some(mut request) = waiting.pop_front() {
                turns += 1;
                request.left -= 1;
                if request.left == 0 {
                    done += 1;
                    letters += request.name.len();
                } else {
                    waiting.push_back(request);
                }
            }
        }
    }
    println!("deque_of_objects n={n} turns={turns} done={done} letters={letters}");
}

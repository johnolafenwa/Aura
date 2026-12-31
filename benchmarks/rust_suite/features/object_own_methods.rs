//! Builds messages with methods that consume and return the object.
struct Message {
    subject: String,
    tags: Vec<String>,
    urgent: bool,
}

impl Message {
    fn tag(self, name: &str) -> Message {
        let mut tags = self.tags;
        tags.push(name.to_string());
        Message {
            subject: self.subject,
            tags,
            urgent: self.urgent,
        }
    }

    fn hurry(self) -> Message {
        Message {
            subject: self.subject,
            tags: self.tags,
            urgent: true,
        }
    }

    fn size(&self) -> usize {
        self.subject.len() + self.tags.iter().map(|tag| tag.len()).sum::<usize>()
    }
}

pub fn run(args: &[String]) {
    let n: i64 = args[0].parse().unwrap();
    let mut total = 0;
    let mut urgent = 0;
    for i in 0..n {
        let mut message = Message {
            subject: format!("note {i}"),
            tags: Vec::new(),
            urgent: false,
        }
        .tag("inbox")
        .tag("work");
        if i % 3 == 0 {
            message = message.hurry();
        }
        if message.urgent {
            urgent += 1;
        }
        total += message.size();
    }
    println!("object_own_methods n={n} total={total} urgent={urgent}");
}

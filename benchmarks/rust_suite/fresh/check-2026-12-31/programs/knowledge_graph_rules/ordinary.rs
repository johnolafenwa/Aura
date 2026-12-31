// Derive new facts from an agent's memory with joined rules. See ../../SPEC.md.
use std::collections::{HashMap, HashSet, VecDeque};

const TOOLS: i64 = 40;
const COMPANIES: i64 = 60;
const CITIES: i64 = 30;
const COUNTRIES: i64 = 6;
const MOD: i64 = 1000000007;

type Index = HashMap<String, HashMap<String, Vec<String>>>;

struct Rng {
    state: i64,
}

impl Rng {
    fn next(&mut self) -> i64 {
        self.state = self.state * 48271 % 2147483647;
        self.state
    }
}

struct Fact {
    subject: String,
    relation: String,
    target: String,
}

struct Rule {
    // first(x, y) and second(y, z) gives result(x, z)
    first: String,
    second: String,
    result: String,
    derived: i64,
}

#[derive(Default)]
struct KnowledgeGraph {
    known: HashSet<(String, String, String)>,
    targets: Index,
    subjects: Index,
    waiting: VecDeque<Fact>,
    steps: i64,
}

impl KnowledgeGraph {
    fn add(&mut self, subject: &str, relation: &str, target: &str) -> bool {
        let key = (subject.to_string(), relation.to_string(), target.to_string());
        if self.known.contains(&key) {
            return false;
        }
        self.known.insert(key);
        self.waiting.push_back(Fact { subject: subject.to_string(), relation: relation.to_string(), target: target.to_string() });
        true
    }

    fn derive(&mut self, rules: &mut [Rule]) {
        while let Some(fact) = self.waiting.pop_front() {
            self.steps += 1;
            index(&mut self.targets, &fact.relation, &fact.subject, &fact.target);
            index(&mut self.subjects, &fact.relation, &fact.target, &fact.subject);
            for rule in rules.iter_mut() {
                if rule.first == fact.relation {
                    for target in find(&self.targets, &rule.second, &fact.target) {
                        if self.add(&fact.subject, &rule.result, &target) {
                            rule.derived += 1;
                        }
                    }
                }
                if rule.second == fact.relation {
                    for subject in find(&self.subjects, &rule.first, &fact.subject) {
                        if self.add(&subject, &rule.result, &fact.target) {
                            rule.derived += 1;
                        }
                    }
                }
            }
        }
    }
}

fn find(table: &Index, relation: &str, key: &str) -> Vec<String> {
    table.get(relation).and_then(|names| names.get(key)).cloned().unwrap_or_default()
}

fn index(table: &mut Index, relation: &str, key: &str, value: &str) {
    if !table.contains_key(relation) {
        table.insert(relation.to_string(), HashMap::new());
    }
    let names = table.get_mut(relation).unwrap();
    match names.get_mut(key) {
        Some(values) => values.push(value.to_string()),
        None => {
            names.insert(key.to_string(), vec![value.to_string()]);
        }
    }
}

fn add_given_facts(graph: &mut KnowledgeGraph, rng: &mut Rng, people: i64) {
    for city in 0..CITIES {
        graph.add(&format!("city_{city}"), "located_in", &format!("country_{}", city % COUNTRIES));
    }
    for company in 0..COMPANIES {
        graph.add(&format!("company_{company}"), "located_in", &format!("city_{}", rng.next() % CITIES));
    }
    for tool in 0..TOOLS {
        graph.add(&format!("tool_{tool}"), "made_by", &format!("company_{}", rng.next() % COMPANIES));
    }
    for person in 0..people {
        let name = format!("person_{person}");
        graph.add(&name, "works_at", &format!("company_{}", rng.next() % COMPANIES));
        for _ in 0..1 + rng.next() % 3 {
            graph.add(&name, "uses", &format!("tool_{}", rng.next() % TOOLS));
        }
        if person > 0 {
            graph.add(&name, "reports_to", &format!("person_{}", person / 6));
        }
    }
}

fn make_rule(first: &str, second: &str, result: &str) -> Rule {
    Rule { first: first.to_string(), second: second.to_string(), result: result.to_string(), derived: 0 }
}

fn main() {
    let people: i64 = std::env::args().nth(1).and_then(|text| text.parse().ok()).expect("usage: knowledge_graph_rules <people>");
    let mut rng = Rng { state: 3319 };
    let mut graph = KnowledgeGraph::default();
    add_given_facts(&mut graph, &mut rng, people);
    let given = graph.waiting.len();
    let mut rules = [
        make_rule("located_in", "located_in", "located_in"),
        make_rule("works_at", "located_in", "based_in"),
        make_rule("reports_to", "reports_to", "answers_to"),
        make_rule("answers_to", "reports_to", "answers_to"),
        make_rule("uses", "made_by", "customer_of"),
    ];
    graph.derive(&mut rules);

    let mut answers = 0;
    let mut checksum = 0;
    for _ in 0..people / 10 {
        // Who is a customer of this company and based in this country?
        let company = format!("company_{}", rng.next() % COMPANIES);
        let country = format!("country_{}", rng.next() % COUNTRIES);
        for person in find(&graph.subjects, "customer_of", &company) {
            if graph.known.contains(&(person.clone(), "based_in".to_string(), country.clone())) {
                answers += 1;
                let last = *person.as_bytes().last().unwrap() as i64;
                checksum = (checksum * 31 + person.len() as i64 * 7 + last) % MOD;
            }
        }
    }
    let derived: Vec<String> = rules.iter().map(|rule| format!("{}+{}={}", rule.first, rule.second, rule.derived)).collect();
    println!(
        "knowledge_graph_rules people={people} given={given} {} steps={} answers={answers} checksum={checksum}",
        derived.join(" "),
        graph.steps
    );
}

// The client owns a copy of the generated terms, independent of the
// server's tokenizer, posting lists and snapshot. Never use the index to
// decide whether the index itself returned a plausible answer.
use crate::archive::Answer;
use std::collections::{HashMap, HashSet};

pub struct Article {
    year: i64,
    category: String,
    title: Vec<String>,
    body: Vec<String>,
}

impl Article {
    pub fn new(year: i64, category: String, title: Vec<String>, body: Vec<String>) -> Self {
        Self {
            year,
            category,
            title,
            body,
        }
    }

    fn title_points(&self, word: &str) -> usize {
        3 * self.title.iter().filter(|t| *t == word).count()
    }
    fn body_points(&self, word: &str) -> usize {
        self.body.iter().filter(|t| *t == word).count()
    }
    fn points(&self, word: &str) -> usize {
        self.title_points(word) + self.body_points(word)
    }
}

#[derive(Default)]
pub struct Manifest {
    articles: Vec<Option<Article>>,
    categories: HashMap<String, usize>,
    live: usize,
}

impl Manifest {
    pub fn add(&mut self, article: Article) {
        *self.categories.entry(article.category.clone()).or_default() += 1;
        self.articles.push(Some(article));
        self.live += 1;
    }

    pub fn change(&mut self, id: usize, next: Option<Article>) -> Answer<()> {
        let original = self.articles[id - 1].take().ok_or("stale document")?;
        *self
            .categories
            .get_mut(&original.category)
            .ok_or("category")? -= 1;
        if let Some(article) = next {
            *self.categories.entry(article.category.clone()).or_default() += 1;
            self.articles[id - 1] = Some(article);
        } else {
            self.live -= 1;
        }
        Ok(())
    }

    pub fn stats(&self, words: usize, tokens: usize) -> Answer<()> {
        let mut distinct = HashSet::new();
        let mut positions = 0;
        for article in self.articles.iter().flatten() {
            for term in article.title.iter().chain(&article.body) {
                distinct.insert(term.to_ascii_lowercase());
                positions += 1;
            }
        }
        if words != distinct.len() || tokens != positions {
            return Err("vocabulary");
        }
        Ok(())
    }

    pub fn facet(&self, category: &str, count: usize, sum: usize) -> Answer<()> {
        if self.categories.get(category).copied().unwrap_or(0) < count || sum < 2 * count {
            return Err("facet");
        }
        Ok(())
    }

    fn score(&self, score: usize, first: usize, second: usize) -> Answer<()> {
        let raw = first + second;
        if raw == 0 || score < 2 * raw || score > (self.live + 1) * raw {
            return Err("score");
        }
        if first == 0 || second == 0 {
            let factor = score / raw - 1;
            let largest = self.live / factor;
            if score % raw != 0 || largest == 0 || self.live / largest != factor {
                return Err("frequency");
            }
        }
        Ok(())
    }

    pub fn page(&self, order: &str, a: &str, b: &str, rows: &[(usize, usize)]) -> Answer<()> {
        let mut previous = None;
        for &(id, score) in rows {
            let index = id.checked_sub(1).ok_or("zero id")?;
            let doc = self
                .articles
                .get(index)
                .and_then(Option::as_ref)
                .ok_or("stale posting")?;
            let key = match order {
                "rank" => {
                    let left = doc.points(a);
                    let right = doc.points(b);
                    if left == 0 || right == 0 || (a == b && score % (left + right) != 0) {
                        return Err("intersection");
                    }
                    self.score(score, left, right)?;
                    (0, usize::MAX - score, id)
                }
                "newest" => {
                    self.score(score, doc.title_points(a), doc.body_points(b))?;
                    (-doc.year, usize::MAX - score, id)
                }
                "id" => {
                    if doc.category == "c2" {
                        return Err("excluded category");
                    }
                    self.score(score, doc.points(a), 0)?;
                    (0, 0, id)
                }
                _ => return Err("order"),
            };
            if previous.is_some_and(|last| last >= key) {
                return Err("page order");
            }
            previous = Some(key);
        }
        Ok(())
    }
}

pub fn round(
    ranked: &[(usize, usize)],
    filtered: usize,
    same: bool,
    hits: usize,
    score: usize,
) -> Answer<()> {
    if score < 6 * hits || ranked.len() > hits || filtered > hits {
        return Err("match count");
    }
    if same {
        if ranked.len() != hits.min(5) {
            return Err("self intersection");
        }
        if hits <= 5 && ranked.iter().map(|row| row.1).sum::<usize>() != (score - 4 * hits) * 2 {
            return Err("duplicate atom");
        }
    }
    Ok(())
}

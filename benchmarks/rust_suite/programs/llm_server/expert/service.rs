//! Gives each request its number and either answers it or hands it to the engine.

use std::sync::Arc;

use crate::api::{self, Answer, ApiError, Reply, Route};
use crate::engine::{Engine, Output, Request, Settings};
use crate::fault::Result;
use crate::model::Model;
use crate::tokenizer::{Kept, Tokenizer};

pub struct Service {
    model: Arc<Model>,
    tokenizer: Arc<Tokenizer>,
    kept: Kept,
    pub engine: Engine,
    /// When the server started, in seconds since 1970.
    created: u64,
    requests: u64,
}

impl Service {
    pub fn new(
        model: Arc<Model>,
        tokenizer: Arc<Tokenizer>,
        settings: Settings,
        created: u64,
    ) -> Result<Self> {
        let engine = Engine::new(model.clone(), tokenizer.clone(), settings)?;
        Ok(Self {
            model,
            tokenizer,
            kept: Kept::default(),
            engine,
            created,
            requests: 0,
        })
    }

    /// The number of the request, and its answer unless it is queued.
    pub fn request(
        &mut self,
        method: &str,
        target: &str,
        body: &[u8],
        now: u64,
    ) -> (u64, Option<Reply>) {
        self.requests += 1;
        let number = self.requests;
        let reply = self
            .handle(number, method, target, body, now)
            .unwrap_or_else(|error| Some(error.into_reply()));
        if let Some(reply) = &reply {
            self.engine.metrics.answered(reply.status);
        }
        (number, reply)
    }

    /// Counts a request that is not HTTP and gives the answer to it.
    pub fn refuse(&mut self, error: ApiError) -> Reply {
        self.requests += 1;
        self.engine.metrics.answered(error.status);
        error.into_reply()
    }

    fn handle(
        &mut self,
        number: u64,
        method: &str,
        target: &str,
        body: &[u8],
        now: u64,
    ) -> std::result::Result<Option<Reply>, ApiError> {
        let config = &self.model.config;
        let endpoint = match api::route(method, target)? {
            Route::Health => return Ok(Some(Reply::json(200, "{\"status\":\"ok\"}".into()))),
            Route::Models => {
                return Ok(Some(Reply::json(
                    200,
                    api::models_body(&config.name, self.created),
                )))
            }
            Route::Metrics => {
                let body = self.engine.metrics.page(&self.engine.gauges());
                return Ok(Some(Reply {
                    status: 200,
                    content_type: "text/plain; version=0.0.4",
                    body,
                }));
            }
            Route::Generate(endpoint) => endpoint,
        };
        let wanted = api::parse_generation(endpoint, body, &config.name)?;
        let prompt = wanted.prompt.tokens(&self.tokenizer, &mut self.kept);
        wanted
            .prompt
            .check_length(prompt.len(), wanted.max_tokens, config.context)?;
        let request = Request {
            number,
            user: wanted.user,
            prompt,
            max_tokens: wanted.max_tokens,
            sampling: wanted.sampling,
            seed: wanted.seed,
            stops: wanted.stops,
            stream: wanted.stream,
            include_usage: wanted.include_usage,
            answer: Answer::new(endpoint, number, &config.name, self.created),
        };
        self.engine.submit(request, now)?;
        Ok(None)
    }

    pub fn step(&mut self, now: u64) -> Vec<(u64, Output)> {
        self.engine.step(now)
    }
}

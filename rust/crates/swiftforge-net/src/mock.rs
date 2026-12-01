//! A mock fetcher for offline, deterministic tests.

use std::collections::HashMap;

use crate::fetcher::{FetchError, Fetcher, RedirectPolicy};
use crate::response::Response;

/// An in-memory fetcher mapping URLs to responses. Supports a simple
/// redirect form: a response with status 3xx and a `location` header.
#[derive(Default, Clone)]
pub struct MockFetcher {
    routes: HashMap<String, Response>,
}

impl MockFetcher {
    pub fn new() -> Self {
        MockFetcher::default()
    }

    /// Register a 200 response with a content type and body.
    pub fn route(&mut self, url: &str, content_type: &str, body: &str) -> &mut Self {
        self.routes.insert(
            url.to_string(),
            Response {
                status: 200,
                url: url.to_string(),
                headers: vec![("content-type".into(), content_type.into())],
                body: body.as_bytes().to_vec(),
            },
        );
        self
    }

    /// Register a redirect.
    pub fn redirect(&mut self, from: &str, to: &str) -> &mut Self {
        self.routes.insert(
            from.to_string(),
            Response {
                status: 302,
                url: from.to_string(),
                headers: vec![
                    ("location".into(), to.into()),
                    ("content-type".into(), "text/plain".into()),
                ],
                body: Vec::new(),
            },
        );
        self
    }
}

impl Fetcher for MockFetcher {
    fn fetch(&self, url: &str, policy: RedirectPolicy) -> Result<Response, FetchError> {
        let mut current = url.to_string();
        let mut hops = 0;
        loop {
            let resp = self
                .routes
                .get(&current)
                .cloned()
                .ok_or_else(|| FetchError::Transport(format!("no mock route for {current}")))?;
            if (300..400).contains(&resp.status) {
                hops += 1;
                if hops > policy.max {
                    return Err(FetchError::TooManyRedirects);
                }
                let loc = resp
                    .header("location")
                    .ok_or_else(|| FetchError::Transport("redirect without location".into()))?;
                current = resolve(&current, loc);
                continue;
            }
            let mut resp = resp;
            resp.url = current;
            return Ok(resp);
        }
    }
}

/// Resolve a possibly-relative Location against a base URL.
fn resolve(base: &str, location: &str) -> String {
    match url::Url::parse(base) {
        Ok(b) => match b.join(location) {
            Ok(joined) => joined.to_string(),
            Err(_) => location.to_string(),
        },
        Err(_) => location.to_string(),
    }
}
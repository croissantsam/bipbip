//! A mock fetcher for offline, deterministic tests.

use std::collections::HashMap;
use std::sync::Mutex;

use crate::fetcher::{FetchError, FetchRequest, Fetcher, Method, RedirectPolicy};
use crate::response::Response;

/// An in-memory fetcher mapping URLs to responses. Supports a simple
/// redirect form: a response with status 3xx and a `location` header.
#[derive(Default)]
pub struct MockFetcher {
    routes: HashMap<String, Response>,
    /// Bodies a `post` sent, in order: `(url, body)`. Behind a lock so the
    /// mock is `Sync` and can stand in for a transport on a worker thread.
    posts: Mutex<Vec<(String, String)>>,
}

/// `Mutex` is not `Clone`, so a clone is written out: routes and the bodies
/// posted so far are copied, exactly as the `RefCell` field copied before.
impl Clone for MockFetcher {
    fn clone(&self) -> Self {
        MockFetcher {
            routes: self.routes.clone(),
            posts: Mutex::new(self.posts()),
        }
    }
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

    /// The bodies posted so far, as `(url, body)`.
    pub fn posts(&self) -> Vec<(String, String)> {
        self.posts
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }

    /// Register a response with extra headers (e.g. `content-security-policy`).
    pub fn route_with_headers(
        &mut self,
        url: &str,
        content_type: &str,
        body: &str,
        headers: &[(&str, &str)],
    ) -> &mut Self {
        self.route(url, content_type, body);
        if let Some(response) = self.routes.get_mut(url) {
            for (name, value) in headers {
                response.headers.push((name.to_string(), value.to_string()));
            }
        }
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
    fn fetch_request(&self, req: &FetchRequest) -> Result<Response, FetchError> {
        if req.method == Method::Post {
            self.posts
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .push((
                    req.url.clone(),
                    String::from_utf8_lossy(req.body.as_deref().unwrap_or(&[])).into_owned(),
                ));
        }
        // Routes are keyed by URL only: a mock server answers a POST like a GET.
        self.fetch(&req.url, req.policy)
    }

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
//! Resource and response types.

/// A fetched resource: the final URL, content type, and body bytes.
#[derive(Debug, Clone)]
pub struct Resource {
    /// The final URL after redirects.
    pub url: String,
    /// The response content type (e.g. "text/html"), lowercased, no params.
    pub content_type: String,
    /// The raw body bytes.
    pub body: Vec<u8>,
    /// The HTTP status code.
    pub status: u16,
}

impl Resource {
    /// Decode the body as UTF-8 text (lossy).
    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }

    /// Whether this resource is HTML.
    pub fn is_html(&self) -> bool {
        self.content_type.contains("text/html") || self.content_type.contains("application/xhtml")
    }

    /// Whether this resource is CSS.
    pub fn is_css(&self) -> bool {
        self.content_type.contains("text/css")
    }

    /// Whether this resource is JavaScript.
    pub fn is_js(&self) -> bool {
        self.content_type.contains("javascript") || self.content_type.contains("ecmascript")
    }
}

/// A raw HTTP response before resource decoding.
#[derive(Debug, Clone)]
pub struct Response {
    pub status: u16,
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl Response {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(n, _)| n.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }

    /// Content type with parameters stripped and lowercased.
    pub fn content_type(&self) -> String {
        self.header("content-type")
            .unwrap_or("")
            .split(';')
            .next()
            .unwrap_or("")
            .trim()
            .to_ascii_lowercase()
    }

    pub fn into_resource(self) -> Resource {
        let content_type = self.content_type();
        Resource {
            url: self.url,
            content_type,
            body: self.body,
            status: self.status,
        }
    }
}
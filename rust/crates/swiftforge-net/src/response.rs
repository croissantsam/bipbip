//! Resource and response types.

use crate::charset;

/// A fetched resource: the final URL, content type, and body bytes.
#[derive(Debug, Clone)]
pub struct Resource {
    /// The final URL after redirects.
    pub url: String,
    /// The response content type (e.g. "text/html"), lowercased, no params.
    pub content_type: String,
    /// The charset the body was labelled with, if its `Content-Type` named one.
    /// Kept beside the bytes so a decoded view never re-guesses it.
    pub charset: Option<String>,
    /// The raw body bytes.
    pub body: Vec<u8>,
    /// The HTTP status code.
    pub status: u16,
}

impl Resource {
    /// Decode the body as text in its own charset (lossy, UTF-8 by default).
    pub fn text(&self) -> String {
        charset::decode(&self.body, self.charset.as_deref())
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

    /// The charset its `Content-Type` names, normalised.
    pub fn charset(&self) -> Option<String> {
        charset::charset_from_content_type(self.header("content-type").unwrap_or(""))
    }

    /// Decode the body as text in the charset the response named.
    pub fn text(&self) -> String {
        charset::decode(&self.body, self.charset().as_deref())
    }

    pub fn into_resource(self) -> Resource {
        let content_type = self.content_type();
        let charset = self.charset();
        Resource {
            url: self.url,
            content_type,
            charset,
            body: self.body,
            status: self.status,
        }
    }
}
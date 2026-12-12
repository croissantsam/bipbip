//! ClearKey's wire format: key ids in init data, keys in a license.
//!
//! ClearKey is the one key system the engine implements. It reads two JSON
//! documents, both defined by the W3C's Clear Key specification: the page's
//! init data names one or more key ids (`{"kids":["<base64url>"]}`), and the
//! license answers with the keys (`{"keys":[{"kty":"oct","kid":"…","k":"…"}]}`).
//! Both use unpadded base64url, so the decoder is the URL-safe alphabet.
//!
//! A document this module cannot read yields no key instead of a guessed one:
//! the session then reports the key id as missing, and the caller refuses the
//! sample.

/// One key id and its key, both 16 bytes (AES-128).
pub type KeyPair = ([u8; 16], [u8; 16]);

/// Decode unpadded base64url.
pub fn decode_b64url(text: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(text.len() * 3 / 4);
    let mut accumulator = 0u32;
    let mut bits = 0u32;
    for byte in text.bytes() {
        if byte == b'=' {
            break;
        }
        let value = match byte {
            b'A'..=b'Z' => byte - b'A',
            b'a'..=b'z' => byte - b'a' + 26,
            b'0'..=b'9' => byte - b'0' + 52,
            b'-' | b'+' => 62,
            b'_' | b'/' => 63,
            _ => return None,
        };
        accumulator = (accumulator << 6) | u32::from(value);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((accumulator >> bits) as u8);
            accumulator &= (1 << bits) - 1;
        }
    }
    Some(out)
}

/// Encode unpadded base64url.
pub fn encode_b64url(bytes: &[u8]) -> String {
    const ALPHABET: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b = [
            chunk[0],
            chunk.get(1).copied().unwrap_or(0),
            chunk.get(2).copied().unwrap_or(0),
        ];
        let n = (u32::from(b[0]) << 16) | (u32::from(b[1]) << 8) | u32::from(b[2]);
        out.push(ALPHABET[(n >> 18) as usize & 63] as char);
        out.push(ALPHABET[(n >> 12) as usize & 63] as char);
        if chunk.len() > 1 {
            out.push(ALPHABET[(n >> 6) as usize & 63] as char);
        }
        if chunk.len() > 2 {
            out.push(ALPHABET[n as usize & 63] as char);
        }
    }
    out
}

/// A 16-byte key id or key from its base64url text.
fn sixteen(text: &str) -> Option<[u8; 16]> {
    decode_b64url(text)?.try_into().ok()
}

/// The license request `generateRequest` answers: the key ids the init data
/// named, as ClearKey's own `keyids` request.
pub fn license_request(kids: &[[u8; 16]]) -> String {
    let listed: Vec<String> = kids
        .iter()
        .map(|kid| format!("\"{}\"", encode_b64url(kid)))
        .collect();
    format!("{{\"kids\":[{}],\"type\":\"temporary\"}}", listed.join(","))
}

/// The key ids an init data document names.
///
/// `keyids` data is the JSON above. A `cenc` init data the engine reads is the
/// 16 raw bytes of one key id; anything else names no key, and the session says
/// so rather than invent one.
pub fn kids_from_init_data(data: &[u8]) -> Vec<[u8; 16]> {
    if let Ok(text) = std::str::from_utf8(data) {
        if let Some(Json::Object(root)) = parse(text) {
            if let Some(Json::Array(kids)) = field(&root, "kids") {
                return kids
                    .iter()
                    .filter_map(|kid| match kid {
                        Json::String(text) => sixteen(text),
                        _ => None,
                    })
                    .collect();
            }
        }
    }
    if data.len() == 16 {
        let mut kid = [0u8; 16];
        kid.copy_from_slice(data);
        return vec![kid];
    }
    Vec::new()
}

/// The keys a ClearKey license carries, in document order.
pub fn license_keys(text: &str) -> Vec<KeyPair> {
    let Some(Json::Object(root)) = parse(text) else {
        return Vec::new();
    };
    let Some(Json::Array(keys)) = field(&root, "keys") else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for key in keys {
        let Json::Object(entries) = key else {
            continue;
        };
        let kind = match field(entries, "kty") {
            Some(Json::String(kind)) => kind,
            _ => continue,
        };
        if kind != "oct" {
            continue;
        }
        let (Some(Json::String(kid)), Some(Json::String(k))) =
            (field(entries, "kid"), field(entries, "k"))
        else {
            continue;
        };
        if let (Some(kid), Some(key)) = (sixteen(kid), sixteen(k)) {
            out.push((kid, key));
        }
    }
    out
}

fn field<'a>(entries: &'a [(String, Json)], name: &str) -> Option<&'a Json> {
    entries
        .iter()
        .find(|(key, _)| key == name)
        .map(|(_, value)| value)
}

/// The subset of JSON both documents use. A value this parser does not name is
/// kept as `Other`: its presence never turns into a key.
#[derive(Debug, PartialEq)]
enum Json {
    Object(Vec<(String, Json)>),
    Array(Vec<Json>),
    String(String),
    Other,
}

fn parse(text: &str) -> Option<Json> {
    let mut parser = Parser {
        bytes: text.as_bytes(),
        at: 0,
    };
    parser.skip_ws();
    let value = parser.value()?;
    parser.skip_ws();
    (parser.at == parser.bytes.len()).then_some(value)
}

struct Parser<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl Parser<'_> {
    fn skip_ws(&mut self) {
        while matches!(self.bytes.get(self.at), Some(b' ' | b'\t' | b'\n' | b'\r')) {
            self.at += 1;
        }
    }

    fn value(&mut self) -> Option<Json> {
        match *self.bytes.get(self.at)? {
            b'{' => self.object(),
            b'[' => self.array(),
            b'"' => self.string().map(Json::String),
            _ => {
                self.skip_token();
                Some(Json::Other)
            }
        }
    }

    fn object(&mut self) -> Option<Json> {
        self.at += 1;
        let mut entries = Vec::new();
        self.skip_ws();
        if self.bytes.get(self.at) == Some(&b'}') {
            self.at += 1;
            return Some(Json::Object(entries));
        }
        loop {
            self.skip_ws();
            let key = self.string()?;
            self.skip_ws();
            if self.bytes.get(self.at) != Some(&b':') {
                return None;
            }
            self.at += 1;
            self.skip_ws();
            let value = self.value()?;
            entries.push((key, value));
            self.skip_ws();
            match self.bytes.get(self.at)? {
                b',' => self.at += 1,
                b'}' => {
                    self.at += 1;
                    return Some(Json::Object(entries));
                }
                _ => return None,
            }
        }
    }

    fn array(&mut self) -> Option<Json> {
        self.at += 1;
        let mut values = Vec::new();
        self.skip_ws();
        if self.bytes.get(self.at) == Some(&b']') {
            self.at += 1;
            return Some(Json::Array(values));
        }
        loop {
            self.skip_ws();
            values.push(self.value()?);
            self.skip_ws();
            match self.bytes.get(self.at)? {
                b',' => self.at += 1,
                b']' => {
                    self.at += 1;
                    return Some(Json::Array(values));
                }
                _ => return None,
            }
        }
    }

    fn string(&mut self) -> Option<String> {
        if self.bytes.get(self.at) != Some(&b'"') {
            return None;
        }
        self.at += 1;
        let mut out = String::new();
        loop {
            let byte = *self.bytes.get(self.at)?;
            self.at += 1;
            match byte {
                b'"' => return Some(out),
                b'\\' => {
                    let escaped = *self.bytes.get(self.at)?;
                    self.at += 1;
                    out.push(match escaped {
                        b'"' => '"',
                        b'\\' => '\\',
                        b'/' => '/',
                        b'b' => '\u{8}',
                        b'f' => '\u{c}',
                        b'n' => '\n',
                        b'r' => '\r',
                        b't' => '\t',
                        b'u' => {
                            let hex = self.bytes.get(self.at..self.at + 4)?;
                            self.at += 4;
                            let code = u32::from_str_radix(std::str::from_utf8(hex).ok()?, 16).ok()?;
                            char::from_u32(code)?
                        }
                        _ => return None,
                    });
                }
                other => out.push(other as char),
            }
        }
    }

    fn skip_token(&mut self) {
        while let Some(byte) = self.bytes.get(self.at) {
            if matches!(byte, b',' | b'}' | b']' | b' ' | b'\t' | b'\n' | b'\r') {
                break;
            }
            self.at += 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_license_answers_its_key_and_key_id() {
        let kid = "AQIDBAUGBwgJCgsMDQ4PEA";
        let key = "K34VFiiu0qar9xWICc9PPA";
        let text = format!(
            "{{\"keys\":[{{\"kty\":\"oct\",\"kid\":\"{kid}\",\"k\":\"{key}\"}}]}}"
        );
        let pairs = license_keys(&text);
        assert_eq!(pairs.len(), 1);
        assert_eq!(pairs[0].0, [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16]);
        assert_eq!(encode_b64url(&pairs[0].0), kid);
        assert_eq!(encode_b64url(&pairs[0].1), key);
    }

    #[test]
    fn init_data_names_its_kids() {
        let kids = kids_from_init_data(br#"{"kids":["AQIDBAUGBwgJCgsMDQ4PEA"]}"#);
        assert_eq!(kids.len(), 1);
        assert_eq!(encode_b64url(&kids[0]), "AQIDBAUGBwgJCgsMDQ4PEA");
    }

    #[test]
    fn a_license_that_is_not_json_answers_no_key() {
        assert!(license_keys("not a license").is_empty());
        assert!(license_keys("{\"keys\":[{\"kty\":\"RSA\"}]}").is_empty());
    }
}

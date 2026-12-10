//! Decoding of a `Content-Encoding` the HTTP client does not do itself.
//!
//! ureq decodes gzip and brotli on its own and has no zstd feature, so a server
//! that answered `zstd` would hand the engine the compressed bytes: every
//! document, style and script would arrive as binary noise. This module decodes
//! that one coding, in the engine, on the path both transports share.
//!
//! The contract has two halves, and the second is the one that keeps a defect
//! visible: a body that claims `zstd` and does not decode is a transport error.
//! Answering with an empty document instead would render a blank page and hide
//! a broken server or a broken client.
//!
//! Only `zstd` is handled here. A body labelled with another coding is left
//! exactly as it arrived, with its header intact, because this module cannot
//! decode it and must not claim it did. `zstd` behind another coding (`gzip,
//! zstd`) is deliberately not decoded either: the transport has already
//! unwrapped the outer layer, and guessing what is left would be a trap.
//!
//! A streamed body ([`crate::UreqFetcher::open`], SSE, downloads) is not
//! decoded: a reader hands out bytes as they arrive, and a frame decoder would
//! need the whole stream before its first byte. The header stays on that
//! response, so a caller can see why.

use std::io::Read;

use crate::fetcher::FetchError;

/// The codings a response names, lowercased and trimmed, in the order the
/// server applied them.
fn codings(headers: &[(String, String)]) -> Vec<String> {
    headers
        .iter()
        .filter(|(name, _)| name.eq_ignore_ascii_case("content-encoding"))
        .flat_map(|(_, value)| value.split(','))
        .map(|coding| coding.trim().to_ascii_lowercase())
        .filter(|coding| !coding.is_empty())
        .collect()
}

/// Decode the body when `zstd` is its only coding, and drop the headers that
/// would describe the compressed form.
///
/// `headers` is edited in place: once the bytes are decoded, a `content-encoding`
/// that still said `zstd` would make a second reader decode them again, and a
/// `content-length` names a length the body no longer has.
pub fn decode_zstd(
    headers: &mut Vec<(String, String)>,
    body: Vec<u8>,
) -> Result<Vec<u8>, FetchError> {
    let named = codings(headers);
    let only_zstd = match named.as_slice() {
        [one] => one == "zstd",
        [identity, one] => identity == "identity" && one == "zstd",
        _ => false,
    };
    if !only_zstd {
        return Ok(body);
    }
    let decoded = zstd_decompress(&body)?;
    headers.retain(|(name, _)| {
        !name.eq_ignore_ascii_case("content-encoding") && !name.eq_ignore_ascii_case("content-length")
    });
    Ok(decoded)
}

/// One zstd frame stream, decoded whole.
///
/// The error carries the reason: a truncated frame and a body that is not zstd
/// at all are different defects, and a report that says only "invalid" sends the
/// reader looking in the wrong place.
fn zstd_decompress(body: &[u8]) -> Result<Vec<u8>, FetchError> {
    let mut decoder = ruzstd::StreamingDecoder::new(body)
        .map_err(|e| FetchError::Transport(format!("zstd: {e}")))?;
    let mut out = Vec::with_capacity(body.len() * 3);
    decoder
        .read_to_end(&mut out)
        .map_err(|e| FetchError::Transport(format!("zstd: {e}")))?;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn header(value: &str) -> Vec<(String, String)> {
        vec![("content-encoding".to_string(), value.to_string())]
    }

    #[test]
    fn a_body_without_zstd_is_left_alone() {
        let mut headers = header("br");
        let body = vec![1, 2, 3];
        assert_eq!(decode_zstd(&mut headers, body.clone()).unwrap(), body);
        assert_eq!(headers, header("br"), "an undecoded body keeps its header");
    }

    #[test]
    fn a_body_that_is_not_zstd_is_an_error_that_names_the_coding() {
        let mut headers = header("zstd");
        let error = decode_zstd(&mut headers, b"not a frame".to_vec()).unwrap_err();
        assert!(format!("{error}").contains("zstd"), "{error}");
    }

    #[test]
    fn zstd_behind_another_coding_is_not_guessed() {
        let mut headers = header("gzip, zstd");
        let body = vec![9, 9];
        assert_eq!(decode_zstd(&mut headers, body.clone()).unwrap(), body);
        assert_eq!(headers, header("gzip, zstd"));
    }
}

//! Minimal source-map (v3) parser: extracts `names` and `mappings`, and maps a
//! generated (line, column) to the original identifier name (for minified
//! export/import linking).

#[derive(Debug, Clone, Default)]
pub struct SourceMap {
    pub names: Vec<String>,
    /// Per generated line: Vec of (gen_col, name_index).
    lines: Vec<Vec<(usize, usize)>>,
}

impl SourceMap {
    /// Parse a source-map JSON string.
    pub fn parse(json: &str) -> Option<SourceMap> {
        let names = extract_names(json)?;
        let mappings = extract_mappings(json)?;
        let mut lines: Vec<Vec<(usize, usize)>> = Vec::new();
        let mut gen_col = 0usize;
        let mut name_idx = 0usize;
        let mut src_idx = 0usize;
        let mut src_line = 0usize;
        let mut src_col = 0usize;
        for line in mappings.split(';') {
            gen_col = 0;
            let mut segs = Vec::new();
            for seg in line.split(',') {
                if seg.is_empty() {
                    continue;
                }
                let vals = vlq_decode(seg);
                if vals.is_empty() {
                    continue;
                }
                gen_col = (gen_col as i64 + vals[0]).max(0) as usize;
                if vals.len() >= 4 {
                    src_idx = (src_idx as i64 + vals[1]).max(0) as usize;
                    src_line = (src_line as i64 + vals[2]).max(0) as usize;
                    src_col = (src_col as i64 + vals[3]).max(0) as usize;
                    if vals.len() >= 5 {
                        name_idx = (name_idx as i64 + vals[4]).max(0) as usize;
                        segs.push((gen_col, name_idx));
                    }
                }
            }
            lines.push(segs);
        }
        Some(SourceMap { names, lines })
    }

    /// The original name at a generated (0-based line, 0-based column).
    pub fn original_name(&self, line: usize, col: usize) -> Option<&str> {
        let segs = self.lines.get(line)?;
        let mut best = None;
        for &(gc, ni) in segs {
            if gc <= col {
                best = Some(ni);
            } else {
                break;
            }
        }
        let ni = best?;
        self.names.get(ni).map(|s| s.as_str())
    }
}

/// Extract the "names" JSON array.
fn extract_names(json: &str) -> Option<Vec<String>> {
    let key = "\"names\":";
    let start = json.find(key)? + key.len();
    let bytes = json.as_bytes();
    let mut i = start;
    while i < bytes.len() && bytes[i] != b'[' {
        i += 1;
    }
    if i >= bytes.len() {
        return None;
    }
    i += 1; // '['
    let mut out = Vec::new();
    while i < bytes.len() && bytes[i] != b']' {
        if bytes[i] == b'"' {
            i += 1;
            let s = i;
            while i < bytes.len() && bytes[i] != b'"' {
                i += 1;
            }
            out.push(json[s..i].to_string());
            i += 1;
        } else {
            i += 1;
        }
    }
    Some(out)
}

/// Extract the "mappings" string value.
fn extract_mappings(json: &str) -> Option<String> {
    let key = "\"mappings\":\"";
    let start = json.find(key)? + key.len();
    let bytes = json.as_bytes();
    let mut i = start;
    let mut out = String::new();
    while i < bytes.len() && bytes[i] != b'"' {
        if bytes[i] == b'\\' {
            i += 1;
            continue;
        }
        out.push(bytes[i] as char);
        i += 1;
    }
    Some(out)
}

/// Decode one VLQ segment into signed ints.
fn vlq_decode(seg: &str) -> Vec<i64> {
    const B64: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = Vec::new();
    let mut shift = 0u32;
    let mut value = 0i64;
    for c in seg.bytes() {
        let d = B64.iter().position(|&x| x == c).unwrap_or(0) as i64;
        value += (d & 31) << shift;
        if d & 32 != 0 {
            shift += 5;
            continue;
        }
        let neg = value & 1 != 0;
        value >>= 1;
        out.push(if neg { -value } else { value });
        value = 0;
        shift = 0;
    }
    out
}

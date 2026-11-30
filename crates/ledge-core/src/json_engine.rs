use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::time::Instant;

const PREVIEW_STR_CHARS: usize = 120;
const INSPECT_TEXT_CHARS: usize = 16_000;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JsonSummary {
    pub source_label: String,
    pub raw_bytes: usize,
    pub root_type: String,
    pub root_child_count: usize,
    pub total_nodes: usize,
    pub max_depth: usize,
    pub parse_ms: u64,
    /// Only returned for small documents (<= 120 KB) so raw-edit mode stays instant.
    pub editable_text: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JsonNodeItem {
    pub key: String,
    pub path: String,
    pub value_type: String,
    pub child_count: usize,
    pub preview: String,
    pub expandable: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JsonChildrenPage {
    pub path: String,
    pub total: usize,
    pub offset: usize,
    pub items: Vec<JsonNodeItem>,
    pub has_more: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JsonSearchHit {
    pub path: String,
    pub key: String,
    pub value_type: String,
    pub preview: String,
    pub matched_in: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JsonSearchResult {
    pub query: String,
    pub total_matches: usize,
    pub capped: bool,
    pub elapsed_ms: u64,
    pub hits: Vec<JsonSearchHit>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JsonNodePreview {
    pub path: String,
    pub value_type: String,
    pub child_count: usize,
    pub preview_text: String,
    pub truncated: bool,
    pub looks_like_nested_json: bool,
}

pub struct JsonSession {
    root: Value,
    source_label: String,
    raw_bytes: usize,
    total_nodes: usize,
    max_depth: usize,
}

impl JsonSession {
    pub fn parse(raw: &str, source_label: impl Into<String>) -> Result<(Self, JsonSummary), String> {
        let started = Instant::now();
        let cleaned = raw.trim_start_matches('\u{feff}').trim();
        if cleaned.is_empty() {
            return Err("JSON 内容为空".to_string());
        }
        let raw_bytes = cleaned.len();
        let root: Value = parse_value_lenient(cleaned)?;

        let (total_nodes, max_depth) = count_nodes_and_depth(&root);
        let parse_ms = started.elapsed().as_millis() as u64;
        let source_label = source_label.into();

        let editable_text = if raw_bytes <= 120_000 {
            Some(cleaned.to_string())
        } else {
            None
        };

        let summary = JsonSummary {
            source_label: source_label.clone(),
            raw_bytes,
            root_type: value_type_name(&root).to_string(),
            root_child_count: child_count(&root),
            total_nodes,
            max_depth,
            parse_ms,
            editable_text,
        };

        Ok((
            Self {
                root,
                source_label,
                raw_bytes,
                total_nodes,
                max_depth,
            },
            summary,
        ))
    }

    pub fn summary(&self) -> JsonSummary {
        JsonSummary {
            source_label: self.source_label.clone(),
            raw_bytes: self.raw_bytes,
            root_type: value_type_name(&self.root).to_string(),
            root_child_count: child_count(&self.root),
            total_nodes: self.total_nodes,
            max_depth: self.max_depth,
            parse_ms: 0,
            editable_text: if self.raw_bytes <= 120_000 {
                serde_json::to_string_pretty(&self.root).ok()
            } else {
                None
            },
        }
    }

    pub fn get_children(
        &self,
        path: &str,
        offset: usize,
        limit: usize,
    ) -> Result<JsonChildrenPage, String> {
        let target = resolve_path(&self.root, path)
            .ok_or_else(|| format!("找不到路径：{}", path))?;
        let cap = limit.clamp(1, 500);
        let mut items = Vec::new();
        let total = match target {
            Value::Object(map) => {
                let total = map.len();
                for (k, v) in map.iter().skip(offset).take(cap) {
                    items.push(JsonNodeItem {
                        key: k.clone(),
                        path: format_child_key_path(path, k),
                        value_type: value_type_name(v).to_string(),
                        child_count: child_count(v),
                        preview: short_value_preview(v),
                        expandable: matches!(v, Value::Object(m) if !m.is_empty())
                            || matches!(v, Value::Array(a) if !a.is_empty()),
                    });
                }
                total
            }
            Value::Array(arr) => {
                let total = arr.len();
                for (idx, v) in arr.iter().enumerate().skip(offset).take(cap) {
                    items.push(JsonNodeItem {
                        key: format!("[{}]", idx),
                        path: format!("{}[{}]", path, idx),
                        value_type: value_type_name(v).to_string(),
                        child_count: child_count(v),
                        preview: short_value_preview(v),
                        expandable: matches!(v, Value::Object(m) if !m.is_empty())
                            || matches!(v, Value::Array(a) if !a.is_empty()),
                    });
                }
                total
            }
            _ => 0,
        };
        let has_more = offset + items.len() < total;
        Ok(JsonChildrenPage {
            path: path.to_string(),
            total,
            offset,
            items,
            has_more,
        })
    }

    pub fn inspect_node(&self, path: &str) -> Result<JsonNodePreview, String> {
        let target = resolve_path(&self.root, path)
            .ok_or_else(|| format!("找不到路径：{}", path))?;
        let looks_like_nested_json = match target {
            Value::String(s) => {
                let t = s.trim();
                ((t.starts_with('{') && t.ends_with('}'))
                    || (t.starts_with('[') && t.ends_with(']')))
                    && validate_json_lenient(t)
            }
            _ => false,
        };

        let (preview_text, truncated) = format_capped_preview(target, INSPECT_TEXT_CHARS);
        Ok(JsonNodePreview {
            path: path.to_string(),
            value_type: value_type_name(target).to_string(),
            child_count: child_count(target),
            preview_text,
            truncated,
            looks_like_nested_json,
        })
    }

    /// Formats the full untruncated node for direct Rust-to-clipboard copy (zero UI lag!).
    pub fn serialize_node_for_copy(&self, path: &str, mode: &str) -> Result<String, String> {
        if mode == "path" {
            return Ok(path.to_string());
        }
        let target = resolve_path(&self.root, path)
            .ok_or_else(|| format!("找不到路径：{}", path))?;
        match mode {
            "raw" => match target {
                Value::String(s) => Ok(s.clone()),
                Value::Null => Ok("null".to_string()),
                Value::Bool(b) => Ok(b.to_string()),
                Value::Number(n) => Ok(n.to_string()),
                _ => serde_json::to_string_pretty(target).map_err(|e| e.to_string()),
            },
            "minify" => serde_json::to_string(target).map_err(|e| e.to_string()),
            _ => serde_json::to_string_pretty(target).map_err(|e| e.to_string()),
        }
    }

    pub fn extract_nested_json_string(&self, path: &str) -> Result<String, String> {
        let target = resolve_path(&self.root, path)
            .ok_or_else(|| format!("找不到路径：{}", path))?;
        match target {
            Value::String(s) => Ok(s.clone()),
            _ => Err("该节点不是字符串类型".to_string()),
        }
    }

    /// Ultra-fast iterative search across arbitrarily deep/large JSON trees.
    /// Zero heap allocations on non-matching nodes for single-keyword ASCII searches.
    pub fn search(&self, query: &str, scope: &str, limit: usize) -> JsonSearchResult {
        let started = Instant::now();
        let trimmed = query.trim();
        if trimmed.is_empty() {
            return JsonSearchResult {
                query: String::new(),
                total_matches: 0,
                capped: false,
                elapsed_ms: 0,
                hits: Vec::new(),
            };
        }

        let cap = limit.clamp(1, 500);
        let mut hits = Vec::with_capacity(cap.min(64));
        let mut total_matches = 0usize;

        // Fast exact JSONPath shortcut when user types `$.foo.bar[0]`
        if trimmed.starts_with("$.") || trimmed.starts_with("$[") || trimmed == "$" {
            if let Some(node) = resolve_path(&self.root, trimmed) {
                total_matches += 1;
                hits.push(JsonSearchHit {
                    path: trimmed.to_string(),
                    key: last_segment_label(trimmed),
                    value_type: value_type_name(node).to_string(),
                    preview: short_value_preview(node),
                    matched_in: "path".to_string(),
                });
            }
        }

        let tokens: Vec<String> = trimmed
            .split_whitespace()
            .map(|t| t.to_ascii_lowercase())
            .filter(|t| !t.is_empty())
            .collect();
        if tokens.is_empty() {
            return JsonSearchResult {
                query: trimmed.to_string(),
                total_matches,
                capped: false,
                elapsed_ms: started.elapsed().as_millis() as u64,
                hits,
            };
        }

        let check_key = scope == "all" || scope == "key";
        let check_val = scope == "all" || scope == "value";
        let check_path = scope == "path" || trimmed.contains('.') || trimmed.contains('[');

        enum Step<'a> {
            Enter {
                key: Option<SearchSeg<'a>>,
                val: &'a Value,
            },
            Leave,
        }

        let mut path_stack: Vec<SearchSeg<'_>> = Vec::with_capacity(32);
        let mut stack: Vec<Step<'_>> = Vec::with_capacity(256);
        stack.push(Step::Enter {
            key: None,
            val: &self.root,
        });

        let mut num_buf = String::with_capacity(32);
        let mut exact_dedup = hits.first().map(|h| h.path.clone());

        while let Some(step) = stack.pop() {
            match step {
                Step::Leave => {
                    path_stack.pop();
                }
                Step::Enter { key, val } => {
                    if let Some(seg) = key {
                        path_stack.push(seg);
                        stack.push(Step::Leave);
                    }

                    let mut matched_in: Option<&'static str> = None;

                    // 1. Key match
                    if check_key {
                        if let Some(SearchSeg::Key(k)) = key {
                            if matches_all_tokens(k, &tokens) {
                                matched_in = Some("key");
                            }
                        }
                    }

                    // 2. Primitive value match
                    if matched_in.is_none() && check_val {
                        match val {
                            Value::String(s) => {
                                if matches_all_tokens(s, &tokens) {
                                    matched_in = Some("value");
                                }
                            }
                            Value::Number(n) => {
                                num_buf.clear();
                                use std::fmt::Write;
                                let _ = write!(&mut num_buf, "{}", n);
                                if matches_all_tokens(&num_buf, &tokens) {
                                    matched_in = Some("value");
                                }
                            }
                            Value::Bool(b) => {
                                let bs = if *b { "true" } else { "false" };
                                if matches_all_tokens(bs, &tokens) {
                                    matched_in = Some("value");
                                }
                            }
                            Value::Null => {
                                if matches_all_tokens("null", &tokens) {
                                    matched_in = Some("value");
                                }
                            }
                            _ => {}
                        }
                    }

                    // 3. Path match (only when query looks like a path or scope == "path")
                    if matched_in.is_none() && check_path && !path_stack.is_empty() {
                        let built = build_path_from_segments(&path_stack);
                        if matches_all_tokens(&built, &tokens) {
                            matched_in = Some("path");
                        }
                    }

                    if let Some(where_hit) = matched_in {
                        let full_path = build_path_from_segments(&path_stack);
                        let is_dup = exact_dedup
                            .as_deref()
                            .map(|p| p == full_path)
                            .unwrap_or(false);
                        if !is_dup {
                            total_matches += 1;
                            if hits.len() < cap {
                                let key_label = match key {
                                    Some(SearchSeg::Key(k)) => k.to_string(),
                                    Some(SearchSeg::Index(i)) => format!("[{}]", i),
                                    None => "$".to_string(),
                                };
                                hits.push(JsonSearchHit {
                                    path: full_path,
                                    key: key_label,
                                    value_type: value_type_name(val).to_string(),
                                    preview: short_value_preview(val),
                                    matched_in: where_hit.to_string(),
                                });
                            }
                        } else {
                            exact_dedup = None;
                        }
                    }

                    // Push children in natural order with ZERO temporary Vec allocations!
                    match val {
                        Value::Object(map) => {
                            let start = stack.len();
                            for (k, v) in map {
                                stack.push(Step::Enter {
                                    key: Some(SearchSeg::Key(k.as_str())),
                                    val: v,
                                });
                            }
                            stack[start..].reverse();
                        }
                        Value::Array(arr) => {
                            for (idx, v) in arr.iter().enumerate().rev() {
                                stack.push(Step::Enter {
                                    key: Some(SearchSeg::Index(idx)),
                                    val: v,
                                });
                            }
                        }
                        _ => {}
                    }
                }
            }
        }

        let capped = total_matches > hits.len();
        JsonSearchResult {
            query: trimmed.to_string(),
            total_matches,
            capped,
            elapsed_ms: started.elapsed().as_millis() as u64,
            hits,
        }
    }

    /// Collects all matched raw values for a search query (up to `limit`) for instant bulk copy.
    pub fn collect_search_values(&self, query: &str, scope: &str, limit: usize) -> String {
        let res = self.search(query, scope, limit.clamp(1, 2000));
        let mut lines = Vec::with_capacity(res.hits.len());
        for hit in &res.hits {
            if let Ok(raw) = self.serialize_node_for_copy(&hit.path, "raw") {
                lines.push(raw);
            }
        }
        lines.join("\n")
    }
}

fn count_nodes_and_depth(root: &Value) -> (usize, usize) {
    let mut total = 0usize;
    let mut max_depth = 0usize;
    let mut stack = vec![(root, 1usize)];
    while let Some((node, depth)) = stack.pop() {
        total += 1;
        if depth > max_depth {
            max_depth = depth;
        }
        match node {
            Value::Object(map) => {
                for v in map.values() {
                    stack.push((v, depth + 1));
                }
            }
            Value::Array(arr) => {
                for v in arr {
                    stack.push((v, depth + 1));
                }
            }
            _ => {}
        }
    }
    (total, max_depth)
}

fn value_type_name(v: &Value) -> &'static str {
    match v {
        Value::Null => "null",
        Value::Bool(_) => "bool",
        Value::Number(_) => "number",
        Value::String(_) => "string",
        Value::Array(_) => "array",
        Value::Object(_) => "object",
    }
}

fn child_count(v: &Value) -> usize {
    match v {
        Value::Object(m) => m.len(),
        Value::Array(a) => a.len(),
        _ => 0,
    }
}

fn is_simple_ident(k: &str) -> bool {
    let mut chars = k.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    if !(first.is_ascii_alphabetic() || first == '_' || first == '$') {
        return false;
    }
    chars.all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-' || c == '$')
}

fn format_child_key_path(parent: &str, key: &str) -> String {
    if is_simple_ident(key) {
        format!("{}.{}", parent, key)
    } else {
        let escaped = serde_json::to_string(key).unwrap_or_else(|_| format!("\"{}\"", key));
        format!("{}[{}]", parent, escaped)
    }
}

fn build_path_from_segments<'a>(
    segments: &[impl Copy + IntoPathSegment<'a>],
) -> String {
    let mut out = String::from("$");
    for seg in segments {
        seg.push_to(&mut out);
    }
    out
}

trait IntoPathSegment<'a> {
    fn push_to(self, out: &mut String);
}

fn short_value_preview(v: &Value) -> String {
    match v {
        Value::Null => "null".to_string(),
        Value::Bool(b) => b.to_string(),
        Value::Number(n) => n.to_string(),
        Value::String(s) => {
            let mut out = String::with_capacity(s.len().min(PREVIEW_STR_CHARS + 4));
            out.push('"');
            for (i, ch) in s.chars().enumerate() {
                if i >= PREVIEW_STR_CHARS {
                    out.push('…');
                    break;
                }
                match ch {
                    '\n' => out.push_str("\\n"),
                    '\r' => {}
                    '\t' => out.push_str("\\t"),
                    _ => out.push(ch),
                }
            }
            out.push('"');
            out
        }
        Value::Array(a) => {
            if a.is_empty() {
                "[]".to_string()
            } else {
                format!("[ {} 项 ]", a.len())
            }
        }
        Value::Object(m) => {
            if m.is_empty() {
                "{}".to_string()
            } else {
                let sample_keys: Vec<&str> = m.keys().take(3).map(|s| s.as_str()).collect();
                let suffix = if m.len() > 3 { ", …" } else { "" };
                format!("{{ {} 键: {}{} }}", m.len(), sample_keys.join(", "), suffix)
            }
        }
    }
}

fn last_segment_label(path: &str) -> String {
    if path == "$" {
        return "$".to_string();
    }
    if let Some(pos) = path.rfind('.') {
        let tail = &path[pos + 1..];
        if !tail.is_empty() && !tail.contains('[') {
            return tail.to_string();
        }
    }
    if let Some(pos) = path.rfind('[') {
        return path[pos..].to_string();
    }
    path.to_string()
}

/// Fast case-insensitive multi-token substring match without heap allocation for ASCII text.
fn matches_all_tokens(haystack: &str, lower_tokens: &[String]) -> bool {
    if haystack.is_ascii() {
        let h_bytes = haystack.as_bytes();
        for tok in lower_tokens {
            let n_bytes = tok.as_bytes();
            if n_bytes.is_empty() {
                continue;
            }
            if n_bytes.len() > h_bytes.len() {
                return false;
            }
            let found = h_bytes.windows(n_bytes.len()).any(|w| {
                w.iter()
                    .zip(n_bytes.iter())
                    .all(|(a, b)| a.to_ascii_lowercase() == *b)
            });
            if !found {
                return false;
            }
        }
        true
    } else {
        let lower = haystack.to_lowercase();
        lower_tokens.iter().all(|tok| lower.contains(tok.as_str()))
    }
}

/// Resolves standard JSONPath expressions (`$`, `$.a.b[0]["x.y"]`) in O(depth).
pub fn resolve_path<'a>(root: &'a Value, path: &str) -> Option<&'a Value> {
    let mut cur = root;
    let mut rest = path.trim();
    if rest == "$" || rest.is_empty() {
        return Some(cur);
    }
    if let Some(stripped) = rest.strip_prefix('$') {
        rest = stripped;
    }

    while !rest.is_empty() {
        if let Some(after_dot) = rest.strip_prefix('.') {
            let end = after_dot
                .find(|c| c == '.' || c == '[')
                .unwrap_or(after_dot.len());
            let key = &after_dot[..end];
            if key.is_empty() {
                return None;
            }
            cur = cur.as_object()?.get(key)?;
            rest = &after_dot[end..];
        } else if let Some(after_br) = rest.strip_prefix('[') {
            if after_br.starts_with('"') {
                // Parse JSON-escaped string key inside ["..."]
                let mut escaped = false;
                let mut end_quote = None;
                for (i, ch) in after_br.char_indices().skip(1) {
                    if escaped {
                        escaped = false;
                        continue;
                    }
                    if ch == '\\' {
                        escaped = true;
                    } else if ch == '"' {
                        end_quote = Some(i);
                        break;
                    }
                }
                let q = end_quote?;
                let json_str = &after_br[..=q];
                let key: String = serde_json::from_str(json_str).ok()?;
                let after_q = &after_br[q + 1..];
                let after_close = after_q.strip_prefix(']')?;
                cur = cur.as_object()?.get(&key)?;
                rest = after_close;
            } else {
                let close = after_br.find(']')?;
                let idx: usize = after_br[..close].trim().parse().ok()?;
                cur = cur.as_array()?.get(idx)?;
                rest = &after_br[close + 1..];
            }
        } else {
            // Allow bare key prefix without leading dot (e.g. `data.items[0]`)
            let end = rest.find(|c| c == '.' || c == '[').unwrap_or(rest.len());
            let key = &rest[..end];
            cur = cur.as_object()?.get(key)?;
            rest = &rest[end..];
        }
    }

    Some(cur)
}

/// Formats a pretty JSON preview safely capped to `max_chars` without allocating
/// gigabytes on multi-megabyte subtrees.
fn format_capped_preview(val: &Value, max_chars: usize) -> (String, bool) {
    struct CappedWriter {
        buf: Vec<u8>,
        max_bytes: usize,
        truncated: bool,
    }
    impl std::io::Write for CappedWriter {
        fn write(&mut self, data: &[u8]) -> std::io::Result<usize> {
            if self.buf.len() >= self.max_bytes {
                self.truncated = true;
                return Err(std::io::Error::new(std::io::ErrorKind::Other, "capped"));
            }
            let remain = self.max_bytes - self.buf.len();
            if data.len() > remain {
                self.buf.extend_from_slice(&data[..remain]);
                self.truncated = true;
                return Err(std::io::Error::new(std::io::ErrorKind::Other, "capped"));
            }
            self.buf.extend_from_slice(data);
            Ok(data.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    // For plain strings, show cleanly truncated text with quotes
    if let Value::String(s) = val {
        if s.chars().count() <= max_chars {
            return (s.clone(), false);
        }
        let clipped: String = s.chars().take(max_chars).collect();
        return (format!("{}\n…（预览已截断，点下方按钮可复制 100% 完整内容）", clipped), true);
    }

    let mut writer = CappedWriter {
        buf: Vec::with_capacity(max_chars.min(16_384)),
        max_bytes: max_chars,
        truncated: false,
    };
    let _ = serde_json::to_writer_pretty(&mut writer, val);
    // Ensure valid UTF-8 boundary if truncated mid-multibyte char
    while !writer.buf.is_empty() && std::str::from_utf8(&writer.buf).is_err() {
        writer.buf.pop();
    }
    let mut text = String::from_utf8(writer.buf).unwrap_or_default();
    if writer.truncated {
        text.push_str("\n…（预览已截断以防卡顿，下方复制按钮会复制 100% 完整数据）");
    }
    (text, writer.truncated)
}

/// Fast two-tier JSON validator: zero-alloc strict parse first, falling back to
/// lenient repair (unquoted `null`/numeric keys, `NaN`/`Infinity`, trailing commas).
pub fn validate_json_lenient(raw: &str) -> bool {
    if serde_json::from_str::<serde::de::IgnoredAny>(raw).is_ok() {
        return true;
    }
    let repaired = sanitize_lenient_json(raw);
    serde_json::from_str::<serde::de::IgnoredAny>(&repaired).is_ok()
}

/// Fast two-tier JSON parser: strict `serde_json` first, falling back to lenient repair
/// for real-world debug responses containing unquoted `null` keys, numeric keys, `NaN`, etc.
pub fn parse_value_lenient(raw: &str) -> Result<Value, String> {
    match serde_json::from_str::<Value>(raw) {
        Ok(v) => Ok(v),
        Err(first_err) => {
            let repaired = sanitize_lenient_json(raw);
            serde_json::from_str::<Value>(&repaired)
                .map_err(|_| format!("JSON 语法错误：{}", first_err))
        }
    }
}

/// Linear O(N) sanitizer that repairs common non-standard debug JSON outside string literals:
/// - Unquoted object keys such as `{null: ...}`, `{123: ...}`, `{true: ...}`, `{foo: ...}`
/// - Bare `NaN`, `Infinity`, `-Infinity` float literals
/// - Python/JS literals (`None`, `True`, `False`, `undefined`)
/// - Trailing commas before `}` or `]`
pub fn sanitize_lenient_json(input: &str) -> String {
    let bytes = input.as_bytes();
    let len = bytes.len();
    let mut out: Vec<u8> = Vec::with_capacity(len + 64);
    let mut stack: Vec<u8> = Vec::with_capacity(32);
    let mut expect_key = false;
    let mut i = 0usize;

    while i < len {
        let b = bytes[i];

        // 1. Quoted string literal: copy verbatim including escape sequences
        if b == b'"' {
            out.push(b'"');
            i += 1;
            let mut escaped = false;
            while i < len {
                let c = bytes[i];
                out.push(c);
                i += 1;
                if escaped {
                    escaped = false;
                } else if c == b'\\' {
                    escaped = true;
                } else if c == b'"' {
                    break;
                }
            }
            expect_key = false;
            continue;
        }

        // 2. Whitespace
        if b.is_ascii_whitespace() {
            out.push(b);
            i += 1;
            continue;
        }

        // 3. Structural delimiters
        match b {
            b'{' => {
                stack.push(b'{');
                out.push(b'{');
                expect_key = true;
                i += 1;
                continue;
            }
            b'[' => {
                stack.push(b'[');
                out.push(b'[');
                expect_key = false;
                i += 1;
                continue;
            }
            b'}' | b']' => {
                // Strip stray trailing comma right before closing bracket/brace
                let mut back = out.len();
                while back > 0 && out[back - 1].is_ascii_whitespace() {
                    back -= 1;
                }
                if back > 0 && out[back - 1] == b',' {
                    out.remove(back - 1);
                }
                stack.pop();
                out.push(b);
                expect_key = false;
                i += 1;
                continue;
            }
            b',' => {
                out.push(b',');
                expect_key = stack.last() == Some(&b'{');
                i += 1;
                continue;
            }
            b':' => {
                out.push(b':');
                expect_key = false;
                i += 1;
                continue;
            }
            _ => {}
        }

        // 4. Unquoted object key (e.g. `{null: ...}`, `{123: ...}`, `{key_name: ...}`)
        if expect_key {
            let start = i;
            while i < len {
                let c = bytes[i];
                if c.is_ascii_whitespace() || c == b':' || c == b',' || c == b'}' || c == b']' {
                    break;
                }
                i += 1;
            }
            let mut look = i;
            while look < len && bytes[look].is_ascii_whitespace() {
                look += 1;
            }
            if look < len && bytes[look] == b':' && i > start {
                let tok = &input[start..i];
                out.push(b'"');
                for ch in tok.bytes() {
                    if ch == b'"' || ch == b'\\' {
                        out.push(b'\\');
                    }
                    out.push(ch);
                }
                out.push(b'"');
                expect_key = false;
                continue;
            } else {
                out.extend_from_slice(&bytes[start..i]);
                expect_key = false;
                continue;
            }
        }

        // 5. Special bare value literals (`NaN`, `Infinity`, `-Infinity`, `None`, `True`, `False`, `undefined`)
        if let Some((replacement, adv)) = match_lenient_value_token(bytes, i) {
            out.extend_from_slice(replacement);
            i += adv;
            continue;
        }

        out.push(b);
        i += 1;
    }

    String::from_utf8(out).unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned())
}

fn is_ident_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_' || b == b'$'
}

fn match_lenient_value_token(bytes: &[u8], i: usize) -> Option<(&'static [u8], usize)> {
    const RULES: &[(&[u8], &[u8])] = &[
        (b"-Infinity", b"\"-Infinity\""),
        (b"Infinity", b"\"Infinity\""),
        (b"NaN", b"\"NaN\""),
        (b"undefined", b"null"),
        (b"None", b"null"),
        (b"True", b"true"),
        (b"False", b"false"),
    ];
    let rest = &bytes[i..];
    for &(pat, rep) in RULES {
        if rest.starts_with(pat) {
            let after = i + pat.len();
            if after >= bytes.len() || !is_ident_byte(bytes[after]) {
                return Some((rep, pat.len()));
            }
        }
    }
    None
}

// Implement helper trait for the private PathSeg inside `search` via a clean module-level type.
#[derive(Clone, Copy)]
enum SearchSeg<'a> {
    Key(&'a str),
    Index(usize),
}

impl<'a> IntoPathSegment<'a> for SearchSeg<'a> {
    fn push_to(self, out: &mut String) {
        match self {
            SearchSeg::Key(k) => {
                if is_simple_ident(k) {
                    out.push('.');
                    out.push_str(k);
                } else {
                    let escaped =
                        serde_json::to_string(k).unwrap_or_else(|_| format!("\"{}\"", k));
                    out.push('[');
                    out.push_str(&escaped);
                    out.push(']');
                }
            }
            SearchSeg::Index(i) => {
                use std::fmt::Write;
                let _ = write!(out, "[{}]", i);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_paths_with_special_keys_and_arrays() {
        let raw = r#"{
            "code": 200,
            "data": {
                "a.b": "dotted-val",
                "用户": [
                    { "token": "jwt-xyz-123", "nested": "{\"ok\":true}" }
                ]
            }
        }"#;
        let (session, summary) = JsonSession::parse(raw, "test").unwrap();
        assert_eq!(summary.root_type, "object");
        assert!(summary.total_nodes >= 7);

        let hit = session.search("jwt-xyz", "value", 50);
        assert_eq!(hit.total_matches, 1);
        let token_path = &hit.hits[0].path;
        assert_eq!(
            session.serialize_node_for_copy(token_path, "raw").unwrap(),
            "jwt-xyz-123"
        );

        let dotted = session.search("dotted-val", "all", 50);
        assert_eq!(dotted.total_matches, 1);
        assert_eq!(
            session
                .serialize_node_for_copy(&dotted.hits[0].path, "raw")
                .unwrap(),
            "dotted-val"
        );

        let nested_hit = session.search("nested", "key", 10);
        let preview = session.inspect_node(&nested_hit.hits[0].path).unwrap();
        assert!(preview.looks_like_nested_json);
    }

    #[test]
    fn paginates_and_searches_large_json_quickly() {
        let mut items = Vec::with_capacity(5000);
        for i in 0..5000 {
            items.push(format!(
                r#"{{"id":{},"orderNo":"ORD-{:06}","status":"{}"}}"#,
                i,
                i,
                if i == 4321 { "SPECIAL_MATCH" } else { "OK" }
            ));
        }
        let big = format!(r#"{{"list":[{}]}}"#, items.join(","));
        let (session, summary) = JsonSession::parse(&big, "postman").unwrap();
        assert!(summary.raw_bytes > 200_000);
        assert!(summary.editable_text.is_none());

        let page1 = session.get_children("$.list", 0, 50).unwrap();
        assert_eq!(page1.total, 5000);
        assert_eq!(page1.items.len(), 50);
        assert!(page1.has_more);

        let res = session.search("SPECIAL_MATCH", "all", 50);
        assert_eq!(res.total_matches, 1);
        assert_eq!(res.hits[0].path, "$.list[4321].status");

        let exact = session.search("$.list[4321].orderNo", "all", 50);
        assert!(exact.hits.iter().any(|h| h.path == "$.list[4321].orderNo"));

        // Verify capped root preview returns immediately without hanging on large JSON!
        let root_prev = session.inspect_node("$").unwrap();
        assert!(root_prev.truncated);
        assert!(root_prev.preview_text.len() < 20_000);
    }

    #[test]
    fn parses_null_empty_and_nonstandard_debug_json_keys() {
        // Covers: unquoted `null` key, empty `""` key, quoted `"null"` key, `NaN`, trailing comma
        let weird = r#"{
            null: {"Score": NaN, "name": "null_key_hit"},
            "": {"inner": 42},
            12345: "numeric_key",
            "literal_text": "{null: not_touched}",
        }"#;
        assert!(validate_json_lenient(weird));
        let (session, summary) = JsonSession::parse(weird, "postman").unwrap();
        assert_eq!(summary.root_type, "object");

        let hit = session.search("null_key_hit", "all", 20);
        assert_eq!(hit.total_matches, 1);
        assert_eq!(hit.hits[0].path, "$.null.name");

        let empty_hit = session.search("42", "value", 20);
        assert_eq!(empty_hit.total_matches, 1);
        assert_eq!(empty_hit.hits[0].path, "$[\"\"].inner");
        assert_eq!(
            session
                .serialize_node_for_copy("$[\"\"].inner", "raw")
                .unwrap(),
            "42"
        );

        // String literal contents must NEVER be altered
        assert_eq!(
            session
                .serialize_node_for_copy("$.literal_text", "raw")
                .unwrap(),
            "{null: not_touched}"
        );
    }
}

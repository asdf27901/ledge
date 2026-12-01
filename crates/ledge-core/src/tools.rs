use base64::Engine;
use chrono::{DateTime, Local, NaiveDateTime, TimeZone, Utc};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SmartClipInsight {
    /// "smart-ts" | "smart-jwt" | "smart-url" | "smart-b64" | "smart-escaped-json"
    pub kind: &'static str,
    pub label: String,
    pub primary_btn: &'static str,
    pub primary_value: String,
    pub secondary_btn: &'static str,
    pub secondary_value: String,
    pub detail_text: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TimestampResult {
    pub seconds: i64,
    pub milliseconds: i64,
    pub local_formatted: String,
    pub iso_utc: String,
}

pub fn format_json(input: &str, pretty: bool) -> Result<String, String> {
    let val = match serde_json::from_str::<serde_json::Value>(input.trim()) {
        Ok(serde_json::Value::String(_)) => {
            if let Some(ext) = crate::json_engine::unescape_escaped_json(input) {
                crate::json_engine::parse_value_lenient(&ext.unescaped_json)?
            } else {
                crate::json_engine::parse_value_lenient(input)?
            }
        }
        Ok(v) => v,
        Err(_) => {
            if let Some(ext) = crate::json_engine::unescape_escaped_json(input) {
                crate::json_engine::parse_value_lenient(&ext.unescaped_json)?
            } else {
                crate::json_engine::parse_value_lenient(input)?
            }
        }
    };
    if pretty {
        serde_json::to_string_pretty(&val).map_err(|e| e.to_string())
    } else {
        serde_json::to_string(&val).map_err(|e| e.to_string())
    }
}

pub fn now_timestamp() -> TimestampResult {
    let now = Utc::now();
    build_ts(now)
}

pub fn convert_timestamp(input: &str) -> Result<TimestampResult, String> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return Ok(now_timestamp());
    }

    // 1. Numeric unix timestamp (seconds or milliseconds)
    if let Ok(num) = trimmed.parse::<i64>() {
        let dt = if num.abs() >= 100_000_000_000 {
            DateTime::<Utc>::from_timestamp_millis(num)
        } else {
            DateTime::<Utc>::from_timestamp(num, 0)
        }
        .ok_or_else(|| "时间戳超出有效日期范围".to_string())?;
        return Ok(build_ts(dt));
    }

    // 2. RFC3339 / ISO8601
    if let Ok(dt) = DateTime::parse_from_rfc3339(trimmed) {
        return Ok(build_ts(dt.with_timezone(&Utc)));
    }

    // 3. Common local datetime formats
    for fmt in [
        "%Y-%m-%d %H:%M:%S",
        "%Y/%m/%d %H:%M:%S",
        "%Y-%m-%d %H:%M",
        "%Y-%m-%d",
    ] {
        if let Ok(naive) = NaiveDateTime::parse_from_str(trimmed, fmt) {
            if let Some(local_dt) = Local.from_local_datetime(&naive).single() {
                return Ok(build_ts(local_dt.with_timezone(&Utc)));
            }
        }
    }

    Err("无法解析输入，请填写秒/毫秒时间戳或 YYYY-MM-DD HH:MM:SS".to_string())
}

fn build_ts(dt: DateTime<Utc>) -> TimestampResult {
    let local = dt.with_timezone(&Local);
    TimestampResult {
        seconds: dt.timestamp(),
        milliseconds: dt.timestamp_millis(),
        local_formatted: local.format("%Y-%m-%d %H:%M:%S").to_string(),
        iso_utc: dt.to_rfc3339(),
    }
}

fn compact_one_line(s: &str, max_chars: usize) -> String {
    let mut out = String::new();
    let mut prev_ws = false;
    let mut count = 0usize;
    for ch in s.trim().chars() {
        let is_ws = ch.is_whitespace();
        if is_ws {
            if !prev_ws {
                out.push(' ');
                count += 1;
                prev_ws = true;
            }
        } else {
            out.push(ch);
            count += 1;
            prev_ws = false;
        }
        if count >= max_chars {
            out.push('…');
            break;
        }
    }
    out
}

fn decode_b64_flexible(input: &str) -> Option<Vec<u8>> {
    let s = input.trim();
    if s.is_empty() {
        return None;
    }
    if s.contains('-') || s.contains('_') {
        base64::engine::general_purpose::URL_SAFE_NO_PAD
            .decode(s.trim_end_matches('='))
            .ok()
    } else if s.len() % 4 == 0 {
        base64::engine::general_purpose::STANDARD.decode(s).ok()
    } else {
        base64::engine::general_purpose::STANDARD_NO_PAD
            .decode(s.trim_end_matches('='))
            .ok()
    }
}

fn percent_decode_utf8(input: &str) -> Option<(String, usize)> {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    let mut decoded_escapes = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let h1 = (bytes[i + 1] as char).to_digit(16);
            let h2 = (bytes[i + 2] as char).to_digit(16);
            if let (Some(a), Some(b)) = (h1, h2) {
                out.push(((a << 4) | b) as u8);
                i += 3;
                decoded_escapes += 1;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    if decoded_escapes == 0 {
        return None;
    }
    let s = String::from_utf8(out).ok()?;
    Some((s, decoded_escapes))
}

fn try_smart_timestamp(trimmed: &str) -> Option<SmartClipInsight> {
    if (trimmed.len() != 10 && trimmed.len() != 13) || !trimmed.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let num = trimmed.parse::<i64>().ok()?;
    let secs = if trimmed.len() == 13 { num / 1000 } else { num };
    // Reasonable unix timestamp window: 1975 .. 2200
    if !(157_766_400..=7_258_118_400).contains(&secs) {
        return None;
    }
    let ts = convert_timestamp(trimmed).ok()?;
    let unit = if trimmed.len() == 13 { "毫秒" } else { "秒" };
    Some(SmartClipInsight {
        kind: "smart-ts",
        label: format!("时间戳 · {}", ts.local_formatted),
        primary_btn: "复制时间",
        primary_value: ts.local_formatted.clone(),
        secondary_btn: "ISO",
        secondary_value: ts.iso_utc.clone(),
        detail_text: format!(
            "本地时间: {}\nISO UTC:  {}\n单位: {} ({})",
            ts.local_formatted, ts.iso_utc, unit, trimmed
        ),
    })
}

fn try_smart_jwt(trimmed: &str) -> Option<SmartClipInsight> {
    let token = trimmed
        .strip_prefix("Bearer ")
        .or_else(|| trimmed.strip_prefix("bearer "))
        .unwrap_or(trimmed)
        .trim();
    if token.len() < 24 || token.len() > 16_384 || token.chars().any(char::is_whitespace) {
        return None;
    }
    let parts: Vec<&str> = token.split('.').collect();
    if parts.len() != 3 || parts[0].len() < 6 || parts[1].len() < 6 || parts[2].is_empty() {
        return None;
    }
    let h_bytes = decode_b64_flexible(parts[0])?;
    let p_bytes = decode_b64_flexible(parts[1])?;
    let h_val: serde_json::Value = serde_json::from_slice(&h_bytes).ok()?;
    let p_val: serde_json::Value = serde_json::from_slice(&p_bytes).ok()?;
    let p_obj = p_val.as_object()?;
    if !h_val.is_object() {
        return None;
    }

    let mut summary_parts = Vec::new();
    for key in ["uid", "userId", "user_id", "sub", "name", "username", "role"] {
        if let Some(v) = p_obj.get(key) {
            let val_str = match v {
                serde_json::Value::String(s) => s.clone(),
                serde_json::Value::Number(n) => n.to_string(),
                _ => continue,
            };
            if !val_str.is_empty() {
                summary_parts.push(format!("{}: {}", key, compact_one_line(&val_str, 18)));
                if summary_parts.len() >= 2 {
                    break;
                }
            }
        }
    }
    if let Some(exp) = p_obj.get("exp").and_then(|v| v.as_i64()) {
        let now = Utc::now().timestamp();
        let diff = exp - now;
        if diff <= 0 {
            summary_parts.push("已过期".into());
        } else if diff >= 86400 {
            summary_parts.push(format!("剩 {}天{}时", diff / 86400, (diff % 86400) / 3600));
        } else if diff >= 3600 {
            summary_parts.push(format!("剩 {}时{}分", diff / 3600, (diff % 3600) / 60));
        } else {
            summary_parts.push(format!("剩 {}分", (diff / 60).max(1)));
        }
    }
    let summary = if summary_parts.is_empty() {
        format!("{} 个字段", p_obj.len())
    } else {
        summary_parts.join(" · ")
    };

    let pretty_h = serde_json::to_string_pretty(&h_val).unwrap_or_default();
    let pretty_p = serde_json::to_string_pretty(&p_val).unwrap_or_default();
    Some(SmartClipInsight {
        kind: "smart-jwt",
        label: format!("JWT · {}", summary),
        primary_btn: "复制明文",
        primary_value: pretty_p.clone(),
        secondary_btn: "预览",
        secondary_value: String::new(),
        detail_text: format!("Header\n{}\n\nPayload\n{}", pretty_h, pretty_p),
    })
}

fn try_smart_url_decode(trimmed: &str) -> Option<SmartClipInsight> {
    if trimmed.len() < 6 || trimmed.len() > 16_384 || !trimmed.contains('%') {
        return None;
    }
    let (decoded, esc_count) = percent_decode_utf8(trimmed)?;
    if esc_count < 2 || decoded == trimmed {
        return None;
    }
    // Must produce mostly printable text
    let total = decoded.chars().count();
    if total == 0 {
        return None;
    }
    let printable = decoded
        .chars()
        .filter(|c| !c.is_control() || matches!(c, '\n' | '\r' | '\t'))
        .count();
    if printable * 10 < total * 9 {
        return None;
    }
    Some(SmartClipInsight {
        kind: "smart-url",
        label: format!("URL 解码 · {}", compact_one_line(&decoded, 42)),
        primary_btn: "复制明文",
        primary_value: decoded.clone(),
        secondary_btn: "预览",
        secondary_value: String::new(),
        detail_text: decoded,
    })
}

fn try_smart_base64(trimmed: &str) -> Option<SmartClipInsight> {
    if trimmed.len() < 16 || trimmed.len() > 16_384 || trimmed.chars().any(char::is_whitespace) {
        return None;
    }
    // Skip URLs, paths, pure hex hashes, and dotted tokens
    if trimmed.contains("://") || trimmed.contains('.') {
        return None;
    }
    if trimmed.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    if !trimmed
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/' | b'=' | b'-' | b'_'))
    {
        return None;
    }
    // Require either valid 4-byte block length, padding, or base64url chars
    let has_b64_signal = trimmed.ends_with('=')
        || trimmed.contains('+')
        || trimmed.contains('/')
        || (trimmed.len() % 4 == 0
            && trimmed.bytes().any(|b| b.is_ascii_uppercase())
            && trimmed.bytes().any(|b| b.is_ascii_lowercase())
            && trimmed.bytes().any(|b| b.is_ascii_digit()));
    if !has_b64_signal {
        return None;
    }
    let bytes = decode_b64_flexible(trimmed)?;
    if bytes.len() < 6 {
        return None;
    }
    let decoded = String::from_utf8(bytes).ok()?;
    let total = decoded.chars().count();
    if total < 4 {
        return None;
    }
    let printable = decoded
        .chars()
        .filter(|c| !c.is_control() || matches!(c, '\n' | '\r' | '\t'))
        .count();
    if printable * 20 < total * 19 {
        return None;
    }
    // Require meaningful structure (JSON/punctuation/space/CJK) to avoid false hits on random strings
    let meaningful = decoded.chars().any(|c| {
        !c.is_ascii()
            || matches!(
                c,
                ' ' | '{' | '}' | '[' | ']' | ':' | '=' | '/' | '@' | '?' | '&' | ',' | '.'
            )
    });
    if !meaningful {
        return None;
    }
    let pretty = serde_json::from_str::<serde_json::Value>(&decoded)
        .ok()
        .and_then(|v| serde_json::to_string_pretty(&v).ok())
        .unwrap_or_else(|| decoded.clone());

    Some(SmartClipInsight {
        kind: "smart-b64",
        label: format!("Base64 · {}", compact_one_line(&decoded, 42)),
        primary_btn: "复制明文",
        primary_value: decoded,
        secondary_btn: "预览",
        secondary_value: String::new(),
        detail_text: pretty,
    })
}

fn try_smart_escaped_json(trimmed: &str) -> Option<SmartClipInsight> {
    if trimmed.len() > 2_000_000 {
        return None;
    }
    let ext = crate::json_engine::unescape_escaped_json(trimmed)?;
    let parsed = crate::json_engine::parse_value_lenient(&ext.unescaped_json).ok()?;
    let brief = if ext.unescaped_json.len() >= 10_240 {
        format!("{} KB", ext.unescaped_json.len() / 1024)
    } else {
        match &parsed {
            serde_json::Value::Object(map) => {
                if map.is_empty() {
                    "空对象".to_string()
                } else {
                    format!("{} 键", map.len())
                }
            }
            serde_json::Value::Array(arr) => format!("{} 项", arr.len()),
            _ => return None,
        }
    };

    let head = if ext.layers > 1 {
        format!("转义 JSON({}层)", ext.layers)
    } else {
        "转义 JSON".to_string()
    };

    let pretty_full = if ext.unescaped_json.len() <= 120_000 {
        serde_json::to_string_pretty(&parsed).unwrap_or_else(|_| ext.unescaped_json.clone())
    } else {
        ext.unescaped_json.clone()
    };
    let detail_text = if pretty_full.chars().count() <= 8_000 {
        pretty_full.clone()
    } else {
        let mut s: String = pretty_full.chars().take(8_000).collect();
        s.push_str("\n…（预览已截断，点击「检视」查看完整树形结构）");
        s
    };

    Some(SmartClipInsight {
        kind: "smart-escaped-json",
        label: format!("{} · {}", head, brief),
        primary_btn: "检视",
        primary_value: ext.unescaped_json,
        secondary_btn: "复制",
        secondary_value: pretty_full,
        detail_text,
    })
}

/// Inspects a freshly copied text clip and returns an instant actionable insight for
/// log-escaped JSON, 10/13-digit Unix timestamps, JWT tokens, URL-encoded text, or Base64 strings.
pub fn inspect_smart_clip(raw: &str) -> Option<SmartClipInsight> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Some(esc) = try_smart_escaped_json(trimmed) {
        return Some(esc);
    }
    if trimmed.len() > 16_384 {
        return None;
    }
    try_smart_timestamp(trimmed)
        .or_else(|| try_smart_jwt(trimmed))
        .or_else(|| try_smart_url_decode(trimmed))
        .or_else(|| try_smart_base64(trimmed))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn json_format_and_minify() {
        let pretty = format_json(r#"{"b":2,"a":1}"#, true).unwrap();
        assert!(pretty.contains('\n'));
        let mini = format_json(&pretty, false).unwrap();
        assert!(!mini.contains('\n'));
    }

    #[test]
    fn parses_seconds_and_millis() {
        let r1 = convert_timestamp("1700000000").unwrap();
        assert_eq!(r1.seconds, 1700000000);
        let r2 = convert_timestamp("1700000000000").unwrap();
        assert_eq!(r2.seconds, 1700000000);
    }

    #[test]
    fn detects_smart_timestamp_jwt_base64_and_url() {
        let ts = inspect_smart_clip("1795876595").expect("10-digit ts");
        assert_eq!(ts.kind, "smart-ts");
        assert_eq!(ts.primary_btn, "复制时间");
        assert!(!ts.secondary_value.is_empty());

        let ts_ms = inspect_smart_clip("1795876595123").expect("13-digit ts");
        assert_eq!(ts_ms.kind, "smart-ts");

        // JWT
        let hdr = base64::engine::general_purpose::URL_SAFE_NO_PAD
            .encode(r#"{"alg":"HS256","typ":"JWT"}"#);
        let pay = base64::engine::general_purpose::URL_SAFE_NO_PAD
            .encode(r#"{"uid":180098596,"role":"dev","exp":4102444800}"#);
        let jwt = format!("{}.{}.signature123", hdr, pay);
        let j = inspect_smart_clip(&jwt).expect("jwt");
        assert_eq!(j.kind, "smart-jwt");
        assert!(j.label.contains("uid: 180098596"));
        assert!(j.detail_text.contains("Payload"));

        // Base64
        let b64 = base64::engine::general_purpose::STANDARD
            .encode(r#"{"channelId":180098596,"city":"成都市"}"#);
        let b = inspect_smart_clip(&b64).expect("b64");
        assert_eq!(b.kind, "smart-b64");
        assert!(b.primary_value.contains("成都市"));

        // URL encoded
        let u = inspect_smart_clip("https://api.tt.cn/rank?city=%E6%88%90%E9%83%BD%E5%B8%82&k=%E4%BD%A0%E5%A5%BD")
            .expect("url");
        assert_eq!(u.kind, "smart-url");
        assert!(u.primary_value.contains("成都市"));

        // Escaped log JSON (quoted, unwrapped, log-embedded)
        let esc_log = r#"2026-11-30 INFO resp="{\"code\":200,\"user\":\"roxy\"}""#;
        let ej = inspect_smart_clip(esc_log).expect("escaped log json");
        assert_eq!(ej.kind, "smart-escaped-json");
        assert_eq!(ej.label, "转义 JSON · 2 键");
        assert_eq!(ej.primary_btn, "检视");
        assert_eq!(ej.secondary_btn, "复制");
        assert!(ej.primary_value.contains("\"roxy\""));
        assert!(ej.secondary_value.contains('\n'));

        // Plain normal JSON must NOT trigger smart-escaped-json
        assert!(inspect_smart_clip(r#"{"code":200,"user":"roxy"}"#).is_none());

        // Negative cases: normal prose & plain hex hash
        assert!(inspect_smart_clip("hello world").is_none());
        assert!(inspect_smart_clip("9f4c82e1a3b7d5091234567890abcdef").is_none());
    }
}

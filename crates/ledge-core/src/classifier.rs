use crate::models::ClipKind;

pub fn fingerprint_text(text: &str) -> String {
    format!("t:{}", blake3::hash(text.as_bytes()).to_hex())
}

pub fn fingerprint_bytes(bytes: &[u8]) -> String {
    format!("i:{}", blake3::hash(bytes).to_hex())
}

pub fn make_preview(text: &str) -> String {
    let mut out = String::with_capacity(text.len().min(324));
    let mut count = 0usize;
    for ch in text.chars() {
        if count >= 320 {
            out.push('…');
            break;
        }
        if ch == '\t' {
            out.push_str("  ");
            count += 2;
        } else {
            out.push(ch);
            count += 1;
        }
    }
    out
}

pub fn classify_text(text: &str) -> (ClipKind, String) {
    let trimmed = text.trim();

    // 1. JSON / JSONC object or array (supports huge Postman/Apifox responses up to 16 MB,
    // including `//` / `/* */` comments, trailing commas, `{{var}}` placeholders, and lenient keys)
    if crate::json_engine::looks_like_json_container(trimmed)
        && trimmed.len() <= 16_000_000
        && crate::json_engine::validate_json_lenient(trimmed)
    {
        let first_delim = trimmed
            .bytes()
            .find(|&b| b == b'{' || b == b'[')
            .unwrap_or(b'{');
        let label = if trimmed.len() >= 1024 * 1024 {
            format!(
                "JSON {} · {:.1} MB",
                if first_delim == b'[' { "数组" } else { "对象" },
                trimmed.len() as f64 / (1024.0 * 1024.0)
            )
        } else if trimmed.len() >= 10_240 {
            format!(
                "JSON {} · {} KB",
                if first_delim == b'[' { "数组" } else { "对象" },
                trimmed.len() / 1024
            )
        } else {
            "JSON 片段".to_string()
        };
        return (ClipKind::Json, label);
    }

    // 2. Single-line URL
    if !trimmed.contains('\n')
        && !trimmed.contains(' ')
        && (trimmed.starts_with("https://") || trimmed.starts_with("http://"))
    {
        let host = trimmed
            .trim_start_matches("https://")
            .trim_start_matches("http://")
            .split('/')
            .next()
            .unwrap_or("网页链接");
        return (ClipKind::Url, host.to_string());
    }

    // 3. Common CLI commands
    let first_line = trimmed.lines().next().unwrap_or("").trim();
    let lower = first_line.to_ascii_lowercase();
    let cmd_prefixes = [
        "git ", "cargo ", "npm ", "pnpm ", "yarn ", "docker ", "kubectl ",
        "python ", "py ", "ssh ", "curl ", "winget ", "cd ", "rustc ",
    ];
    if cmd_prefixes.iter().any(|p| lower.starts_with(p)) && trimmed.lines().count() <= 4 {
        return (ClipKind::Command, truncate_title(first_line, 34));
    }

    // 4. Code heuristics
    if trimmed.lines().count() >= 2
        && (trimmed.contains("fn ")
            || trimmed.contains("function ")
            || trimmed.contains("const ")
            || trimmed.contains("import ")
            || trimmed.contains("pub struct ")
            || trimmed.contains("class ")
            || trimmed.contains("=> {"))
    {
        return (ClipKind::Code, truncate_title(first_line, 34));
    }

    let title = if first_line.is_empty() {
        "空白文本".to_string()
    } else {
        truncate_title(first_line, 34)
    };
    (ClipKind::Text, title)
}

pub fn truncate_title(s: &str, max_chars: usize) -> String {
    let mut out = String::new();
    for (idx, ch) in s.chars().enumerate() {
        if idx >= max_chars {
            out.push('…');
            break;
        }
        out.push(ch);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_json_url_command_and_text() {
        assert_eq!(classify_text(r#"{"a":1}"#).0, ClipKind::Json);
        assert_eq!(
            classify_text("{\n  \"uid\": 1,\n  // \"limit\": 12,\n  \"ok\": true,\n}").0,
            ClipKind::Json
        );
        assert_eq!(classify_text("https://tauri.app/v2").0, ClipKind::Url);
        assert_eq!(classify_text("cargo test --workspace").0, ClipKind::Command);
        assert_eq!(classify_text("普通中文记录").0, ClipKind::Text);
    }
}

use pinyin::ToPinyin;

/// Generates compact Chinese pinyin initials + full syllables for FTS5 search.
/// Bounded to the first 1024 characters so huge texts stay fast.
pub fn build_pinyin_index(input: &str) -> String {
    let mut initials = String::new();
    let mut full = String::new();
    let mut has_cjk = false;

    for ch in input.chars().take(1024) {
        if let Some(py) = ch.to_pinyin() {
            has_cjk = true;
            let plain = py.plain();
            if let Some(first) = plain.chars().next() {
                initials.push(first);
            }
            if !full.is_empty() {
                full.push(' ');
            }
            full.push_str(plain);
        } else if ch.is_ascii_alphanumeric() {
            initials.push(ch.to_ascii_lowercase());
        }
    }

    if !has_cjk {
        return String::new();
    }
    format!("{} {}", initials, full)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_chinese_initials() {
        let idx = build_pinyin_index("剪贴板工具");
        assert!(idx.contains("jtbgj"));
        assert!(idx.contains("jian tie ban"));
    }
}

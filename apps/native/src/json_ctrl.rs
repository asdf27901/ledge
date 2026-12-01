use crate::chibi_engine::ChibiEvent;
use crate::island_ctrl::set_island_expanded;
use crate::state::{format_compact_size, AppCore, AppMsg};
use crate::{CaptureHostFilter, CaptureRow, IslandWindow, JsonSearchRow, JsonTreeRow};

use chrono::{Local, TimeZone};
use ledge_core::proxy::{extract_host_display, CaptureStore, HttpCaptureProxy};
use ledge_core::{JsonCaptureMeta, JsonSession};
use slint::{ModelRc, VecModel};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};

pub(crate) fn is_json_file_path(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    lower.ends_with(".json") || lower.ends_with(".jsonl") || lower.ends_with(".ndjson")
}

pub(crate) fn open_json_file_path(st: &mut AppCore, island: &IslandWindow, path: &str) {
    let p = PathBuf::from(path);
    let name = p
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| "JSON 文件".into());

    island.set_active_tab(2);
    island.set_active_tool(0);
    island.set_json_sidebar_open(false);
    set_island_expanded(st, island, true, false);
    st.chibi.trigger_event(ChibiEvent::BigJson);
    st.outer_fx.trigger_event_burst(540.0, 26.0, "#3b82f6", 16);

    st.json_parse_gen += 1;
    let gen = st.json_parse_gen;
    st.active_capture_id = None;
    st.json_session = None;
    st.json_expanded.clear();
    st.json_children_cache.clear();
    st.json_selected_path.clear();
    island.set_json_loading(true);
    island.set_json_error("".into());
    island.set_json_showing_search(false);
    island.set_json_search_query("".into());
    island.set_json_search_stats("".into());
    island.set_json_summary_line(format!("正在读取并解析 {} …", name).into());

    let tx = st.tx.clone();
    let _ = std::thread::Builder::new()
        .name("ledge-json-file".into())
        .spawn(move || {
            let res = std::fs::read_to_string(&p)
                .map_err(|e| format!("读取文件失败: {}", e))
                .and_then(|raw| JsonSession::parse(&raw, name));
            let _ = tx.send(AppMsg::JsonParsed {
                gen,
                capture_id: None,
                result: res,
            });
        });
}


pub(crate) fn start_proxy_if_enabled(
    enabled: bool,
    port: u16,
    data_dir: &PathBuf,
    capture_store: &Arc<Mutex<CaptureStore>>,
    tx: &Sender<AppMsg>,
) -> Result<Option<HttpCaptureProxy>, String> {
    if !enabled {
        return Ok(None);
    }
    let store = capture_store.clone();
    let tx_cb = tx.clone();
    let log_path = Some(data_dir.join("proxy.log"));
    let proxy = HttpCaptureProxy::start(port, log_path, move |meta, raw_json| {
        if let Ok(mut s) = store.lock() {
            s.push(meta.clone(), raw_json);
        }
        let _ = tx_cb.send(AppMsg::JsonCaptured(meta));
    })?;
    Ok(Some(proxy))
}


pub(crate) fn capture_host_display(meta: &JsonCaptureMeta) -> String {
    if !meta.host.trim().is_empty() {
        meta.host.trim().to_string()
    } else {
        extract_host_display(&meta.url)
    }
}

pub(crate) fn format_capture_hms(ms: i64) -> String {
    Local
        .timestamp_millis_opt(ms)
        .single()
        .map(|dt| dt.format("%H:%M:%S").to_string())
        .unwrap_or_else(|| "--:--:--".to_string())
}

pub(crate) fn host_color_bucket(host: &str) -> i32 {
    let mut hash: u32 = 2166136261;
    for b in host.to_ascii_lowercase().bytes() {
        hash ^= b as u32;
        hash = hash.wrapping_mul(16777619);
    }
    (hash % 5) as i32
}

pub(crate) fn is_ip_or_local_host(host: &str) -> bool {
    let low = host.to_ascii_lowercase();
    low.starts_with("localhost")
        || host
            .chars()
            .next()
            .map(|c| c.is_ascii_digit())
            .unwrap_or(false)
}

pub(crate) fn strip_port_from_host(host: &str) -> (&str, Option<&str>) {
    if let Some((d, p)) = host.rsplit_once(':') {
        if p.parse::<u16>().is_ok() {
            return (d, Some(p));
        }
    }
    (host, None)
}

/// Extracts concise, high-signal environment/diff short tags & semantic color tones
/// for a set of unique hosts (e.g. `api-tools.svc-demo.testing.example.com` -> `testing`).
pub(crate) fn compute_host_tag_map(unique_hosts: &[String]) -> HashMap<String, (String, i32)> {
    const ENV_WORDS: &[&str] = &[
        "test",
        "testing",
        "dev",
        "develop",
        "stg",
        "stage",
        "staging",
        "pre",
        "uat",
        "prod",
        "production",
        "gray",
        "canary",
        "beta",
        "alpha",
        "qa",
        "sandbox",
    ];

    let domain_parts: Vec<(&String, &str, Vec<&str>, Option<&str>)> = unique_hosts
        .iter()
        .map(|h| {
            let (dom, port) = strip_port_from_host(h);
            (h, dom, dom.split('.').collect::<Vec<_>>(), port)
        })
        .collect();

    // Only keep `:port` on domain short-tags if two distinct hosts share the same domain with different ports
    let mut domain_counts: HashMap<String, usize> = HashMap::new();
    for (_, dom, _, _) in &domain_parts {
        *domain_counts.entry(dom.to_ascii_lowercase()).or_insert(0) += 1;
    }

    let mut raw_tags: Vec<(String, String, i32)> = Vec::with_capacity(unique_hosts.len());
    for (host, dom, parts, port) in &domain_parts {
        if host.is_empty() {
            raw_tags.push(((*host).clone(), "直推".into(), 0));
            continue;
        }
        if is_ip_or_local_host(host) {
            raw_tags.push(((*host).clone(), (*host).clone(), 2));
            continue;
        }
        let env_seg = parts.iter().copied().find(|seg| {
            let low = seg.to_ascii_lowercase();
            ENV_WORDS.contains(&low.as_str())
                || low
                    .split(['-', '_'])
                    .any(|tok| ENV_WORDS.contains(&tok))
        });
        let diff_seg = parts.iter().enumerate().find_map(|(idx, seg)| {
            let differs = domain_parts.iter().any(|(oh, _, op, _)| {
                *oh != *host
                    && !is_ip_or_local_host(oh)
                    && op.get(idx).map(|os| os != seg).unwrap_or(false)
            });
            if differs {
                Some(*seg)
            } else {
                None
            }
        });
        let mut label = env_seg
            .or(diff_seg)
            .or_else(|| parts.first().copied())
            .unwrap_or(host.as_str())
            .to_string();
        if domain_counts.get(&dom.to_ascii_lowercase()).copied().unwrap_or(0) > 1 {
            if let Some(p) = port {
                label = format!("{}:{}", label, p);
            }
        }
        let low = label.to_ascii_lowercase();
        let tone = if low.contains("prod") {
            1 // emerald: production
        } else if low.contains("test")
            || low.contains("dev")
            || low.contains("stg")
            || low.contains("stage")
            || low.contains("uat")
            || low.contains("pre")
            || low.contains("qa")
            || low.contains("canary")
            || low.contains("gray")
        {
            4 // rose: testing / non-prod
        } else {
            host_color_bucket(host)
        };
        raw_tags.push(((*host).clone(), label, tone));
    }

    // Disambiguate colliding short tags (e.g. two distinct services both in `testing`)
    let mut tag_counts: HashMap<String, usize> = HashMap::new();
    for (_, lbl, _) in &raw_tags {
        *tag_counts.entry(lbl.clone()).or_insert(0) += 1;
    }

    let mut out = HashMap::with_capacity(raw_tags.len());
    for (idx, (host, lbl, tone)) in raw_tags.into_iter().enumerate() {
        let final_lbl = if tag_counts.get(&lbl).copied().unwrap_or(0) > 1 {
            let (_, _, parts, _) = &domain_parts[idx];
            let first = parts.first().copied().unwrap_or("");
            if !first.is_empty() && !first.eq_ignore_ascii_case(&lbl) {
                format!("{}·{}", first, lbl)
            } else {
                lbl
            }
        } else {
            lbl
        };
        out.insert(host, (final_lbl, tone));
    }
    out
}

pub(crate) fn reset_json_inspector_view(st: &mut AppCore, island: &IslandWindow) {
    st.json_session = None;
    st.json_expanded.clear();
    st.json_children_cache.clear();
    st.json_selected_path.clear();
    island.set_json_has_doc(false);
    island.set_json_loading(false);
    island.set_json_error("".into());
    island.set_json_summary_tag("".into());
    island.set_json_summary_tone(0);
    island.set_json_summary_line("".into());
    island.set_json_summary_meta("".into());
    island.set_json_search_query("".into());
    island.set_json_showing_search(false);
    island.set_json_search_stats("".into());
    island.set_json_tree_rows(ModelRc::new(VecModel::<JsonTreeRow>::default()));
    island.set_json_search_hits(ModelRc::new(VecModel::<JsonSearchRow>::default()));
    island.set_json_sel_path("".into());
    island.set_json_sel_meta("".into());
    island.set_json_sel_preview("".into());
    island.set_json_sel_nested_json(false);
}

pub(crate) fn push_captures_to_island(st: &AppCore, island: &IslandWindow) {
    let mut host_order: Vec<String> = Vec::new();
    let mut host_counts: HashMap<String, usize> = HashMap::new();
    for c in &st.captures {
        let h = capture_host_display(c);
        if !host_counts.contains_key(&h) {
            host_order.push(h.clone());
        }
        *host_counts.entry(h).or_insert(0) += 1;
    }

    let tag_map = compute_host_tag_map(&host_order);
    let eff_filter = if !st.capture_host_filter.is_empty()
        && host_counts.contains_key(&st.capture_host_filter)
    {
        st.capture_host_filter.as_str()
    } else {
        ""
    };

    let filter_rows: Vec<CaptureHostFilter> = host_order
        .iter()
        .map(|h| {
            let (tag, tone) = tag_map
                .get(h)
                .cloned()
                .unwrap_or_else(|| (h.clone(), host_color_bucket(h)));
            CaptureHostFilter {
                host: h.clone().into(),
                short_tag: tag.into(),
                tone,
                count: host_counts.get(h).copied().unwrap_or(0) as i32,
                active: eff_filter == h.as_str(),
            }
        })
        .collect();

    let rows: Vec<CaptureRow> = st
        .captures
        .iter()
        .filter(|c| eff_filter.is_empty() || capture_host_display(c) == eff_filter)
        .map(|c| {
            let host = capture_host_display(c);
            let (tag, tone) = tag_map
                .get(&host)
                .cloned()
                .unwrap_or_else(|| (host.clone(), host_color_bucket(&host)));
            CaptureRow {
                id: c.id.clone().into(),
                host: host.into(),
                host_tag: tag.into(),
                host_tone: tone,
                method: c.method.clone().into(),
                status: c.status as i32,
                short_path: c.short_path.clone().into(),
                size_label: format_compact_size(c.size_bytes).into(),
                captured_time: format_capture_hms(c.captured_at).into(),
                url: c.url.clone().into(),
                active: st.active_capture_id.as_deref() == Some(c.id.as_str()),
            }
        })
        .collect();

    island.set_captures_total_count(st.captures.len() as i32);
    island.set_capture_host_filter(eff_filter.into());
    island.set_capture_host_filters(ModelRc::new(VecModel::from(filter_rows)));
    island.set_captures(ModelRc::new(VecModel::from(rows)));
}


pub(crate) fn spawn_json_parse(
    st: &mut AppCore,
    island: &IslandWindow,
    raw: String,
    source_label: String,
    capture_id: Option<String>,
) {
    st.json_parse_gen += 1;
    let gen = st.json_parse_gen;
    island.set_json_loading(true);
    island.set_json_error("".into());
    let tx = st.tx.clone();
    std::thread::spawn(move || {
        let res = JsonSession::parse(&raw, source_label);
        let _ = tx.send(AppMsg::JsonParsed {
            gen,
            capture_id,
            result: res,
        });
    });
}

pub(crate) fn rebuild_json_tree_model(st: &AppCore, island: &IslandWindow) {
    let Some(sess) = &st.json_session else {
        island.set_json_tree_rows(ModelRc::new(VecModel::from(Vec::<JsonTreeRow>::new())));
        return;
    };
    let summary = sess.summary();
    let mut rows = Vec::new();
    let root_expanded = st.json_expanded.contains("$");
    rows.push(JsonTreeRow {
        path: "$".into(),
        key: "$".into(),
        value_type: summary.root_type.clone().into(),
        preview: format!("{} · {} 项", summary.root_type, summary.root_child_count).into(),
        depth: 0,
        expandable: summary.root_child_count > 0,
        expanded: root_expanded,
        is_load_more: false,
        load_more_parent: "".into(),
        load_more_offset: 0,
        selected: st.json_selected_path == "$",
    });
    if root_expanded {
        flatten_json_children(st, "$", 1, &mut rows);
    }
    island.set_json_tree_rows(ModelRc::new(VecModel::from(rows)));
}

pub(crate) fn flatten_json_children(
    st: &AppCore,
    parent: &str,
    depth: i32,
    out: &mut Vec<JsonTreeRow>,
) {
    let Some(page) = st.json_children_cache.get(parent) else {
        return;
    };
    for item in &page.items {
        let is_exp = st.json_expanded.contains(&item.path);
        out.push(JsonTreeRow {
            path: item.path.clone().into(),
            key: item.key.clone().into(),
            value_type: item.value_type.clone().into(),
            preview: item.preview.clone().into(),
            depth,
            expandable: item.expandable,
            expanded: is_exp,
            is_load_more: false,
            load_more_parent: "".into(),
            load_more_offset: 0,
            selected: st.json_selected_path == item.path,
        });
        if is_exp {
            flatten_json_children(st, &item.path, depth + 1, out);
        }
    }
    if page.has_more {
        let remaining = page.total.saturating_sub(page.items.len());
        out.push(JsonTreeRow {
            path: format!("__more__{}", parent).into(),
            key: "".into(),
            value_type: "".into(),
            preview: format!("加载更多 · 剩余 {} 项", remaining).into(),
            depth,
            expandable: false,
            expanded: false,
            is_load_more: true,
            load_more_parent: parent.into(),
            load_more_offset: page.items.len() as i32,
            selected: false,
        });
    }
}

pub(crate) fn select_json_node(st: &mut AppCore, island: &IslandWindow, path: &str) {
    st.json_selected_path = path.to_string();
    if let Some(sess) = &st.json_session {
        if let Ok(prev) = sess.inspect_node(path) {
            island.set_json_sel_path(prev.path.into());
            island.set_json_sel_meta(
                format!(
                    "{} · {} 项{}",
                    prev.value_type,
                    prev.child_count,
                    if prev.truncated { " · 已截断" } else { "" }
                )
                .into(),
            );
            island.set_json_sel_preview(prev.preview_text.into());
            island.set_json_sel_nested_json(prev.looks_like_nested_json);
        }
    }
    rebuild_json_tree_model(st, island);
}


pub(crate) fn open_capture_in_json_tool(st: &mut AppCore, island: &IslandWindow, capture_id: &str) {
    let found = st
        .capture_store
        .lock()
        .ok()
        .and_then(|s| s.get_raw(capture_id));
    island.set_active_tab(2);
    island.set_active_tool(0);
    island.set_json_sidebar_open(st.captures.len() > 1);
    set_island_expanded(st, island, true, false);
    if let Some((meta, raw)) = found {
        let host = capture_host_display(&meta);
        let hms = format_capture_hms(meta.captured_at);
        let lbl = if host.is_empty() {
            format!("{} {} · HTTP {} · {}", meta.method, meta.short_path, meta.status, hms)
        } else {
            format!(
                "{} {}{} · HTTP {} · {}",
                meta.method, host, meta.short_path, meta.status, hms
            )
        };
        spawn_json_parse(st, island, raw, lbl, Some(capture_id.to_string()));
    } else {
        island.set_json_error("该接口捕获记录已过期或不存在".into());
    }
}

pub(crate) fn open_clip_in_json_tool(st: &mut AppCore, island: &IslandWindow, clip_id: &str) {
    let full = st
        .db
        .lock()
        .ok()
        .and_then(|d| d.get_clip_full_text(clip_id).ok().flatten());
    island.set_active_tab(2);
    island.set_active_tool(0);
    island.set_json_sidebar_open(false);
    set_island_expanded(st, island, true, false);
    if let Some(raw) = full {
        spawn_json_parse(st, island, raw, "剪贴板记录".into(), None);
    }
}

pub(crate) fn open_raw_json_in_tool(
    st: &mut AppCore,
    island: &IslandWindow,
    raw: String,
    source_label: impl Into<String>,
) {
    island.set_active_tab(2);
    island.set_active_tool(0);
    island.set_json_sidebar_open(false);
    set_island_expanded(st, island, true, false);
    spawn_json_parse(st, island, raw, source_label.into(), None);
}


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn host_tag_extractor_distinguishes_long_common_prefix_domains() {
        let hosts = vec![
            "api-tools.svc-demo.testing.example.com:8000".to_string(),
            "api-tools.svc-demo.production.example.com:8000".to_string(),
            "127.0.0.1:8080".to_string(),
        ];
        let map = compute_host_tag_map(&hosts);
        assert_eq!(map["api-tools.svc-demo.testing.example.com:8000"], ("testing".into(), 4));
        assert_eq!(map["api-tools.svc-demo.production.example.com:8000"], ("production".into(), 1));
        assert_eq!(map["127.0.0.1:8080"], ("127.0.0.1:8080".into(), 2));

        // Same domain with different ports retains port to disambiguate
        let multi_port = vec![
            "api.testing.example.com:8000".to_string(),
            "api.testing.example.com:9000".to_string(),
        ];
        let map_p = compute_host_tag_map(&multi_port);
        assert_eq!(map_p["api.testing.example.com:8000"].0, "testing:8000");
        assert_eq!(map_p["api.testing.example.com:9000"].0, "testing:9000");

        // Disambiguates colliding env tags across two distinct services
        let colliding = vec![
            "svc-a.testing.example.com".to_string(),
            "svc-b.testing.example.com".to_string(),
        ];
        let map2 = compute_host_tag_map(&colliding);
        assert_eq!(map2["svc-a.testing.example.com"].0, "svc-a·testing");
        assert_eq!(map2["svc-b.testing.example.com"].0, "svc-b·testing");
    }

}

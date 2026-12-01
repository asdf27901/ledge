use crate::island_ctrl::{notify_island, set_island_expanded};
use crate::json_ctrl::{
    capture_host_display, compute_host_tag_map, format_capture_hms, open_capture_in_json_tool,
};
use crate::state::{format_compact_size, AppCore};
use crate::{ClipRow, IslandWindow};

use ledge_core::{convert_timestamp, eval_math_expr, JsonCaptureMeta, QuickCommand};
use ledge_storage::pinyin::build_pinyin_index;
use slint::{Image, ModelRc, VecModel};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum PaletteMode<'a> {
    QuickCommand(&'a str),
    Calc(&'a str),
    Timestamp(&'a str),
    Capture(&'a str),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum PaletteAction {
    RunQuickCommand {
        kind: String,
        command: String,
        name: String,
    },
    CopyOrPasteText {
        text: String,
        label: String,
    },
    OpenCapture {
        capture_id: String,
    },
    OpenJsonTool,
    OpenQuickCommandsTool,
    FillQuery(String),
    Noop,
}

#[derive(Debug, Clone)]
pub(crate) struct PaletteEntry {
    pub(crate) id: String,
    pub(crate) title: String,
    pub(crate) badge: String,
    pub(crate) meta: String,
    pub(crate) detail_text: String,
    pub(crate) primary_label: String,
    pub(crate) copy_text: Option<String>,
    pub(crate) action: PaletteAction,
}

/// Parses unified search bar command prefixes (`>`, `=`, `t `, `ts `, `/`).
/// Normal clipboard search queries (including words like `test` or `token`) return `None`.
pub(crate) fn parse_palette_mode(raw: &str) -> Option<PaletteMode<'_>> {
    let trimmed = raw.trim_start();
    if trimmed.is_empty() {
        return None;
    }

    if let Some(rest) = trimmed
        .strip_prefix('>')
        .or_else(|| trimmed.strip_prefix('＞'))
    {
        return Some(PaletteMode::QuickCommand(rest.trim()));
    }
    if let Some(rest) = trimmed
        .strip_prefix('=')
        .or_else(|| trimmed.strip_prefix('＝'))
    {
        return Some(PaletteMode::Calc(rest.trim()));
    }
    if let Some(rest) = trimmed
        .strip_prefix('/')
        .or_else(|| trimmed.strip_prefix('／'))
    {
        return Some(PaletteMode::Capture(rest.trim()));
    }

    // Timestamp prefix requires trailing whitespace (`t ` / `T ` / `ts ` / `TS `) so normal words like `test` stay in clipboard search
    let lower_bytes = trimmed.as_bytes();
    if lower_bytes.len() >= 2 && matches!(lower_bytes[0], b't' | b'T') {
        let after_t = &trimmed[1..];
        if let Some(rest) = after_t
            .strip_prefix(' ')
            .or_else(|| after_t.strip_prefix('\u{3000}'))
        {
            return Some(PaletteMode::Timestamp(rest.trim()));
        }
        if lower_bytes.len() >= 3 && matches!(lower_bytes[1], b's' | b'S') {
            let after_ts = &trimmed[2..];
            if let Some(rest) = after_ts
                .strip_prefix(' ')
                .or_else(|| after_ts.strip_prefix('\u{3000}'))
            {
                return Some(PaletteMode::Timestamp(rest.trim()));
            }
        }
    }

    None
}

fn quick_cmd_kind_label(kind: &str) -> &'static str {
    match kind {
        "open" => "打开",
        "shell" => "终端",
        "snippet" => "片段",
        _ => "指令",
    }
}

fn build_quick_command_entries(cmds: &[QuickCommand], q: &str) -> Vec<PaletteEntry> {
    let tokens: Vec<String> = q
        .split_whitespace()
        .map(|t| t.to_ascii_lowercase())
        .filter(|t| !t.is_empty())
        .collect();

    let mut out = Vec::new();
    for cmd in cmds.iter().filter(|c| c.enabled) {
        if !tokens.is_empty() {
            let py = build_pinyin_index(&format!("{} {}", cmd.name, cmd.description));
            let hay = format!(
                "{} {} {} {} {}",
                cmd.name.to_lowercase(),
                cmd.description.to_lowercase(),
                cmd.command.to_lowercase(),
                quick_cmd_kind_label(&cmd.kind),
                py.to_lowercase()
            );
            if !tokens.iter().all(|t| hay.contains(t.as_str())) {
                continue;
            }
        }

        let k_lbl = quick_cmd_kind_label(&cmd.kind);
        let primary_label = if cmd.kind == "snippet" {
            "粘贴片段"
        } else {
            "执行指令"
        };
        let meta = if cmd.description.trim().is_empty() {
            format!("快捷指令 · {}", k_lbl)
        } else {
            format!("快捷指令 · {} · {}", k_lbl, cmd.description)
        };
        let detail_text = format!(
            "名称：{}\n类型：{}\n内容：{}\n\n按 Enter 或点击「{}」立即执行",
            cmd.name, k_lbl, cmd.command, primary_label
        );
        out.push(PaletteEntry {
            id: format!("pal:cmd:{}", cmd.id),
            title: cmd.name.clone(),
            badge: k_lbl.to_string(),
            meta,
            detail_text,
            primary_label: primary_label.to_string(),
            copy_text: Some(cmd.command.clone()),
            action: PaletteAction::RunQuickCommand {
                kind: cmd.kind.clone(),
                command: cmd.command.clone(),
                name: cmd.name.clone(),
            },
        });
    }

    if out.is_empty() {
        out.push(PaletteEntry {
            id: "pal:cmd:empty".to_string(),
            title: if q.is_empty() {
                "暂无启用的快捷指令 · 去工具箱添加".to_string()
            } else {
                format!("未匹配到指令「{}」· 打开快捷指令管理", q)
            },
            badge: "管理".to_string(),
            meta: "快捷指令与片段".to_string(),
            detail_text: "可在「工具箱 → 快捷指令与片段」中新增打开路径、Shell 脚本或常用文本片段。".to_string(),
            primary_label: "打开管理".to_string(),
            copy_text: None,
            action: PaletteAction::OpenQuickCommandsTool,
        });
    }

    out
}

fn build_calc_entries(expr: &str) -> Vec<PaletteEntry> {
    if expr.is_empty() {
        let examples = [
            ("1024 * 768", "像素 / 乘法计算"),
            ("(199 + 89) * 0.85", "括号与小数折扣"),
            ("2^10 + sqrt(144)", "幂运算与开方函数"),
            ("0xff + 0b1010", "十六进制 / 二进制混合"),
            ("250 * 15%", "百分比快速计算"),
        ];
        return examples
            .into_iter()
            .enumerate()
            .map(|(i, (ex, desc))| PaletteEntry {
                id: format!("pal:calc:ex:{}", i),
                title: format!("= {}", ex),
                badge: "示例".to_string(),
                meta: format!("即时计算 · {}", desc),
                detail_text: format!(
                    "示例表达式：{}\n\n支持运算符：+  -  *  /  %  ^  **\n支持进制：0x（十六进制）、0b（二进制）、0o（八进制）\n支持函数：sqrt / abs / round / floor / ceil / pow / min / max / ln / log10 / log2 / sin / cos / tan\n支持常量：pi、e（兼容中文全角符号）",
                    ex
                ),
                primary_label: "试算此式".to_string(),
                copy_text: None,
                action: PaletteAction::FillQuery(format!("= {}", ex)),
            })
            .collect();
    }

    match eval_math_expr(expr) {
        Ok(res) => {
            let mut detail_lines = vec![
                format!("表达式：{}", expr),
                format!("结果：  {}", res.formatted),
            ];
            if let Some(g) = &res.grouped {
                detail_lines.push(format!("千分位：{}", g));
            }
            if let Some(h) = &res.hex {
                detail_lines.push(format!("十六进制：{}", h));
            }
            if let Some(b) = &res.binary {
                detail_lines.push(format!("二进制：{}", b));
            }
            detail_lines.push("\n按 Enter 直接粘贴选中项，或点下方「仅复制」仅写入剪贴板。".to_string());
            let detail = detail_lines.join("\n");

            let mut entries = vec![PaletteEntry {
                id: "pal:calc:res".to_string(),
                title: res.formatted.clone(),
                badge: "结果".to_string(),
                meta: format!("计算结果 · {}", expr),
                detail_text: detail.clone(),
                primary_label: "粘贴结果".to_string(),
                copy_text: Some(res.formatted.clone()),
                action: PaletteAction::CopyOrPasteText {
                    text: res.formatted.clone(),
                    label: "计算结果".to_string(),
                },
            }];
            if let Some(g) = res.grouped {
                entries.push(PaletteEntry {
                    id: "pal:calc:grouped".to_string(),
                    title: g.clone(),
                    badge: "千分位".to_string(),
                    meta: format!("千分位格式 · {}", expr),
                    detail_text: detail.clone(),
                    primary_label: "粘贴结果".to_string(),
                    copy_text: Some(g.clone()),
                    action: PaletteAction::CopyOrPasteText {
                        text: g,
                        label: "千分位结果".to_string(),
                    },
                });
            }
            if let Some(h) = res.hex {
                entries.push(PaletteEntry {
                    id: "pal:calc:hex".to_string(),
                    title: h.clone(),
                    badge: "HEX".to_string(),
                    meta: format!("十六进制表示 · {}", expr),
                    detail_text: detail.clone(),
                    primary_label: "粘贴结果".to_string(),
                    copy_text: Some(h.clone()),
                    action: PaletteAction::CopyOrPasteText {
                        text: h,
                        label: "十六进制结果".to_string(),
                    },
                });
            }
            if let Some(b) = res.binary {
                entries.push(PaletteEntry {
                    id: "pal:calc:bin".to_string(),
                    title: b.clone(),
                    badge: "BIN".to_string(),
                    meta: format!("二进制表示 · {}", expr),
                    detail_text: detail.clone(),
                    primary_label: "粘贴结果".to_string(),
                    copy_text: Some(b.clone()),
                    action: PaletteAction::CopyOrPasteText {
                        text: b,
                        label: "二进制结果".to_string(),
                    },
                });
            }
            let eq_line = format!("{} = {}", expr, res.formatted);
            entries.push(PaletteEntry {
                id: "pal:calc:eq".to_string(),
                title: eq_line.clone(),
                badge: "完整算式".to_string(),
                meta: "表达式与结果".to_string(),
                detail_text: detail,
                primary_label: "粘贴算式".to_string(),
                copy_text: Some(eq_line.clone()),
                action: PaletteAction::CopyOrPasteText {
                    text: eq_line,
                    label: "完整算式".to_string(),
                },
            });
            entries
        }
        Err(err) => vec![PaletteEntry {
            id: "pal:calc:err".to_string(),
            title: format!("算式待补全：{}", err),
            badge: "提示".to_string(),
            meta: format!("当前输入：= {}", expr),
            detail_text: format!(
                "错误原因：{}\n\n示例：\n  = 1024 * 768\n  = (199 + 89) * 0.85\n  = 0xff + 16\n  = sqrt(144) + 2^8",
                err
            ),
            primary_label: "继续输入".to_string(),
            copy_text: None,
            action: PaletteAction::Noop,
        }],
    }
}

fn build_timestamp_entries(arg: &str) -> Vec<PaletteEntry> {
    match convert_timestamp(arg) {
        Ok(ts) => {
            let sec_str = ts.seconds.to_string();
            let ms_str = ts.milliseconds.to_string();
            let is_numeric_input = !arg.is_empty() && arg.bytes().all(|b| b.is_ascii_digit() || b == b'-');
            let src_desc = if arg.is_empty() {
                "当前实时时间".to_string()
            } else {
                format!("输入：{}", arg)
            };
            let detail = format!(
                "{}\n\n本地时间： {}\nUnix 秒：  {}\nUnix 毫秒：{}\nISO 8601： {}\n\n按 Enter 直接粘贴选中格式，或使用数字键快捷选择。",
                src_desc, ts.local_formatted, sec_str, ms_str, ts.iso_utc
            );

            let make_row = |id: &str, val: String, badge: &str| PaletteEntry {
                id: id.to_string(),
                title: val.clone(),
                badge: badge.to_string(),
                meta: format!("时间戳互转 · {}", src_desc),
                detail_text: detail.clone(),
                primary_label: "粘贴".to_string(),
                copy_text: Some(val.clone()),
                action: PaletteAction::CopyOrPasteText {
                    text: val,
                    label: badge.to_string(),
                },
            };

            if is_numeric_input {
                // Numeric timestamp input -> prioritize human-readable local time first!
                vec![
                    make_row("pal:ts:local", ts.local_formatted, "本地时间"),
                    make_row("pal:ts:iso", ts.iso_utc, "ISO 8601"),
                    make_row("pal:ts:sec", sec_str, "Unix 秒"),
                    make_row("pal:ts:ms", ms_str, "Unix 毫秒"),
                ]
            } else {
                // Empty (`t `) or date string input -> prioritize Unix seconds first!
                vec![
                    make_row("pal:ts:sec", sec_str, "Unix 秒"),
                    make_row("pal:ts:ms", ms_str, "Unix 毫秒"),
                    make_row("pal:ts:local", ts.local_formatted, "本地时间"),
                    make_row("pal:ts:iso", ts.iso_utc, "ISO 8601"),
                ]
            }
        }
        Err(err) => vec![PaletteEntry {
            id: "pal:ts:err".to_string(),
            title: err.clone(),
            badge: "提示".to_string(),
            meta: format!("时间戳互转 · 输入：{}", arg),
            detail_text: format!(
                "{}\n\n支持格式：\n  t             → 当前时间戳与日期\n  t 1700000000  → 秒级时间戳转日期\n  t 1700000000000 → 毫秒时间戳转日期\n  t 2026-11-30 12:00:00 → 日期转时间戳",
                err
            ),
            primary_label: "继续输入".to_string(),
            copy_text: None,
            action: PaletteAction::Noop,
        }],
    }
}

fn build_capture_entries(captures: &[JsonCaptureMeta], q: &str) -> Vec<PaletteEntry> {
    let mut unique_hosts = Vec::new();
    for c in captures {
        let h = capture_host_display(c);
        if !h.is_empty() && !unique_hosts.contains(&h) {
            unique_hosts.push(h);
        }
    }
    let tag_map = compute_host_tag_map(&unique_hosts);

    let tokens: Vec<String> = q
        .split_whitespace()
        .map(|t| t.to_ascii_lowercase())
        .filter(|t| !t.is_empty())
        .collect();

    let mut out = Vec::new();
    for cap in captures {
        let host = capture_host_display(cap);
        let host_tag = tag_map
            .get(&host)
            .map(|(tag, _)| tag.as_str())
            .unwrap_or(host.as_str());
        if !tokens.is_empty() {
            let hay = format!(
                "{} {} {} {} {} {}",
                cap.method.to_ascii_lowercase(),
                cap.short_path.to_ascii_lowercase(),
                cap.url.to_ascii_lowercase(),
                host.to_ascii_lowercase(),
                host_tag.to_ascii_lowercase(),
                cap.status
            );
            if !tokens.iter().all(|t| hay.contains(t.as_str())) {
                continue;
            }
        }

        let title = if host_tag.is_empty() {
            format!("{} {}", cap.method, cap.short_path)
        } else {
            format!("[{}] {} {}", host_tag, cap.method, cap.short_path)
        };
        let size_lbl = format_compact_size(cap.size_bytes);
        let hms = format_capture_hms(cap.captured_at);
        let detail = format!(
            "接口地址：{}\n请求方法：{}\n状态码：  HTTP {}\n响应体积：{}\n捕获时间：{}\n\n按 Enter 或点击「打开检视」直接进入超大 JSON 树形检索。",
            cap.url, cap.method, cap.status, size_lbl, hms
        );
        out.push(PaletteEntry {
            id: format!("pal:cap:{}", cap.id),
            title,
            badge: format!("{} · {}", cap.status, size_lbl),
            meta: format!("HTTP {} · {} · {}", cap.status, host, hms),
            detail_text: detail,
            primary_label: "打开检视".to_string(),
            copy_text: Some(cap.url.clone()),
            action: PaletteAction::OpenCapture {
                capture_id: cap.id.clone(),
            },
        });
    }

    if out.is_empty() {
        out.push(PaletteEntry {
            id: "pal:cap:empty".to_string(),
            title: if captures.is_empty() {
                "暂无代理捕获记录 · 打开 JSON 检视器".to_string()
            } else {
                format!("未匹配到接口「/{}」· 打开 JSON 检视器", q)
            },
            badge: "JSON".to_string(),
            meta: "本地 HTTP 捕获代理 · 127.0.0.1:27182".to_string(),
            detail_text: "将 Apifox / Postman 代理指向 127.0.0.1:27182 后，大体积接口 JSON 会自动归集到这里。\n按 Enter 可直接打开 JSON 检视器。".to_string(),
            primary_label: "打开检视器".to_string(),
            copy_text: None,
            action: PaletteAction::OpenJsonTool,
        });
    }

    out
}

pub(crate) fn evaluate_palette(st: &AppCore, query: &str) -> Option<(&'static str, Vec<PaletteEntry>)> {
    match parse_palette_mode(query)? {
        PaletteMode::QuickCommand(q) => {
            Some(("指令模式", build_quick_command_entries(&st.quick_cmds, q)))
        }
        PaletteMode::Calc(expr) => Some(("即时计算", build_calc_entries(expr))),
        PaletteMode::Timestamp(arg) => Some(("时间戳", build_timestamp_entries(arg))),
        PaletteMode::Capture(q) => Some(("接口抓包", build_capture_entries(&st.captures, q))),
    }
}

/// Evaluates unified command prefixes on the clipboard search box.
/// Returns `true` if palette mode is active and the UI has been populated; `false` for normal clipboard search.
pub(crate) fn sync_palette_to_island(
    st: &mut AppCore,
    island: &IslandWindow,
    query: &str,
) -> bool {
    let Some((mode_label, entries)) = evaluate_palette(st, query) else {
        let was_active = st.palette_active;
        st.palette_active = false;
        st.palette_entries.clear();
        if was_active {
            island.set_palette_active(false);
            island.set_palette_mode_label("".into());
        }
        return false;
    };

    st.palette_active = true;
    let rows: Vec<ClipRow> = entries
        .iter()
        .map(|e| ClipRow {
            id: e.id.clone().into(),
            kind: "palette".into(),
            kind_label: e.badge.clone().into(),
            title: e.title.clone().into(),
            preview: e.meta.clone().into(),
            source_app: mode_label.into(),
            age: e.badge.clone().into(),
            pinned: false,
            is_json: false,
            is_image: false,
        })
        .collect();
    let keep_sel = entries
        .iter()
        .find(|e| e.id == st.selected_clip_id)
        .map(|e| e.id.clone())
        .or_else(|| entries.first().map(|e| e.id.clone()));

    st.palette_entries = entries;
    island.set_palette_active(true);
    island.set_palette_mode_label(mode_label.into());
    island.set_clips(ModelRc::new(VecModel::from(rows)));
    if let Some(sel_id) = keep_sel {
        select_palette_entry(st, island, &sel_id);
    } else {
        st.selected_clip_id.clear();
        island.set_selected_clip_id("".into());
    }
    true
}

pub(crate) fn select_palette_entry(st: &mut AppCore, island: &IslandWindow, id: &str) {
    st.selected_clip_id = id.to_string();
    let Some(entry) = st.palette_entries.iter().find(|e| e.id == id).cloned() else {
        island.set_selected_clip_id("".into());
        return;
    };
    island.set_selected_clip_id(entry.id.into());
    island.set_selected_clip_title(entry.title.into());
    island.set_selected_clip_meta(entry.meta.into());
    island.set_selected_clip_text(entry.detail_text.into());
    island.set_selected_clip_pinned(false);
    island.set_selected_clip_is_json(false);
    island.set_selected_clip_is_image(false);
    island.set_selected_clip_image(Image::default());
    island.set_palette_primary_label(entry.primary_label.into());
    island.set_palette_has_copy(entry.copy_text.is_some());
}

pub(crate) fn execute_palette_entry(
    st: &mut AppCore,
    island: &IslandWindow,
    id: &str,
    copy_only: bool,
) {
    let Some(entry) = st.palette_entries.iter().find(|e| e.id == id).cloned() else {
        return;
    };

    if copy_only {
        if let Some(txt) = entry.copy_text {
            let _ = ledge_win32::clipboard::write_text_clipboard(&txt);
            notify_island(st, island, "已复制到剪贴板");
        }
        return;
    }

    match entry.action {
        PaletteAction::RunQuickCommand {
            kind,
            command,
            name,
        } => {
            if kind == "snippet" {
                let _ = ledge_win32::clipboard::write_text_clipboard(&command);
                if !st.settings.keep_open_after_paste && !st.panel_pinned {
                    set_island_expanded(st, island, false, false);
                    let tracker = st.paste_tracker.clone();
                    let tx = st.tx.clone();
                    let _ = std::thread::Builder::new()
                        .name("ledge-palette-paste".into())
                        .spawn(move || {
                            std::thread::sleep(std::time::Duration::from_millis(60));
                            let msg = tracker
                                .paste_into_last_target()
                                .unwrap_or_else(|e| e.to_string());
                            let _ = tx.send(crate::state::AppMsg::IslandToast(msg));
                        });
                } else {
                    let msg = st
                        .paste_tracker
                        .paste_into_last_target()
                        .unwrap_or_else(|e| e.to_string());
                    notify_island(st, island, msg);
                }
            } else {
                match ledge_win32::files::run_quick_command(&kind, &command) {
                    Ok(()) => {
                        if !st.panel_pinned {
                            set_island_expanded(st, island, false, false);
                        }
                        notify_island(st, island, format!("已执行 {}", name));
                    }
                    Err(e) => notify_island(st, island, format!("执行失败：{}", e)),
                }
            }
        }
        PaletteAction::CopyOrPasteText { text, label } => {
            let _ = ledge_win32::clipboard::write_text_clipboard(&text);
            if !st.settings.keep_open_after_paste && !st.panel_pinned {
                set_island_expanded(st, island, false, false);
                let tracker = st.paste_tracker.clone();
                let tx = st.tx.clone();
                let _ = std::thread::Builder::new()
                    .name("ledge-palette-paste".into())
                    .spawn(move || {
                        std::thread::sleep(std::time::Duration::from_millis(60));
                        let msg = tracker
                            .paste_into_last_target()
                            .unwrap_or_else(|_| format!("已复制{}", label));
                        let _ = tx.send(crate::state::AppMsg::IslandToast(msg));
                    });
            } else {
                let msg = st
                    .paste_tracker
                    .paste_into_last_target()
                    .unwrap_or_else(|_| format!("已复制{}", label));
                notify_island(st, island, msg);
            }
        }
        PaletteAction::OpenCapture { capture_id } => {
            open_capture_in_json_tool(st, island, &capture_id);
        }
        PaletteAction::OpenJsonTool => {
            island.set_active_tab(2);
            island.set_active_tool(0);
        }
        PaletteAction::OpenQuickCommandsTool => {
            island.set_active_tab(2);
            island.set_active_tool(2);
        }
        PaletteAction::FillQuery(next_q) => {
            island.set_clip_query(next_q.clone().into());
            sync_palette_to_island(st, island, &next_q);
        }
        PaletteAction::Noop => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_all_command_prefixes_without_hijacking_normal_queries() {
        assert_eq!(parse_palette_mode(">"), Some(PaletteMode::QuickCommand("")));
        assert_eq!(
            parse_palette_mode("> powershell"),
            Some(PaletteMode::QuickCommand("powershell"))
        );
        assert_eq!(
            parse_palette_mode("＞目录"),
            Some(PaletteMode::QuickCommand("目录"))
        );
        assert_eq!(parse_palette_mode("= 1+2"), Some(PaletteMode::Calc("1+2")));
        assert_eq!(parse_palette_mode("＝2*3"), Some(PaletteMode::Calc("2*3")));
        assert_eq!(parse_palette_mode("t "), Some(PaletteMode::Timestamp("")));
        assert_eq!(
            parse_palette_mode("t 1700000000"),
            Some(PaletteMode::Timestamp("1700000000"))
        );
        assert_eq!(
            parse_palette_mode("TS 2026-11-30"),
            Some(PaletteMode::Timestamp("2026-11-30"))
        );
        assert_eq!(parse_palette_mode("/"), Some(PaletteMode::Capture("")));
        assert_eq!(
            parse_palette_mode("/order/list"),
            Some(PaletteMode::Capture("order/list"))
        );
        assert_eq!(
            parse_palette_mode("/ testing"),
            Some(PaletteMode::Capture("testing"))
        );

        // Normal clipboard queries must NEVER trigger palette mode
        assert_eq!(parse_palette_mode(""), None);
        assert_eq!(parse_palette_mode("test"), None);
        assert_eq!(parse_palette_mode("token"), None);
        assert_eq!(parse_palette_mode("ts123"), None);
        assert_eq!(parse_palette_mode("剪贴板"), None);
    }

    #[test]
    fn builds_quick_cmd_calc_and_timestamp_entries() {
        let cmds = vec![
            QuickCommand {
                id: "1".into(),
                name: "打开用户目录".into(),
                description: "主文件夹".into(),
                command: "C:\\Users\\tt".into(),
                kind: "open".into(),
                enabled: true,
            },
            QuickCommand {
                id: "2".into(),
                name: "停用项".into(),
                description: "disabled".into(),
                command: "echo no".into(),
                kind: "shell".into(),
                enabled: false,
            },
        ];
        // Pinyin initial match works (`yhml` -> 用户目录)
        let hits = build_quick_command_entries(&cmds, "yhml");
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].title, "打开用户目录");

        // Calc results include grouped & hex variants
        let calc = build_calc_entries("1024 * 1024");
        assert_eq!(calc[0].title, "1048576");
        assert!(calc.iter().any(|e| e.badge == "千分位" && e.title == "1,048,576"));
        assert!(calc.iter().any(|e| e.badge == "HEX" && e.title == "0x100000"));

        // Numeric timestamp prioritizes local time; empty `t ` prioritizes Unix seconds
        let ts_num = build_timestamp_entries("1700000000");
        assert_eq!(ts_num[0].badge, "本地时间");
        let ts_now = build_timestamp_entries("");
        assert_eq!(ts_now[0].badge, "Unix 秒");
    }
}

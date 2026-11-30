use base64::Engine;
use crate::{CustomCharacterPack, SpriteStateSlice};
use serde::Deserialize;
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

const MAX_ASSET_BYTES: u64 = 10 * 1024 * 1024;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct PackManifest {
    id: Option<String>,
    name: Option<String>,
    /// "puppet" | "spritesheet" | "animated"
    #[serde(default = "default_kind")]
    kind: String,
    /// "mage" | "sword" | "general"
    #[serde(default = "default_archetype")]
    archetype: String,
    /// Optional lore move-set style: "sylphy" | "roxy" | "rudeus" | "eris"
    #[serde(default)]
    style: String,
    #[serde(default = "default_aura")]
    aura_color: String,
    #[serde(default = "default_fx")]
    signature_fx: String,
    // puppet
    upper_image: Option<String>,
    full_image: Option<String>,
    #[serde(default = "default_hip_x")]
    hip_x: f64,
    #[serde(default = "default_hip_y")]
    hip_y: f64,
    #[serde(default = "default_leg")]
    leg_color: String,
    #[serde(default = "default_far_leg")]
    far_leg_color: String,
    #[serde(default = "default_boot")]
    boot_color: String,
    #[serde(default = "default_far_boot")]
    far_boot_color: String,
    // spritesheet
    sheet_image: Option<String>,
    #[serde(default)]
    frame_width: u32,
    #[serde(default)]
    frame_height: u32,
    #[serde(default = "default_fps")]
    fps: u32,
    #[serde(default)]
    sprite_states: HashMap<String, SpriteStateSlice>,
    // animated
    #[serde(default)]
    states: HashMap<String, String>,
}

fn default_kind() -> String {
    "puppet".to_string()
}
fn default_archetype() -> String {
    "general".to_string()
}
fn default_aura() -> String {
    "#38bdf8".to_string()
}
fn default_fx() -> String {
    "sparkle".to_string()
}
fn default_hip_x() -> f64 {
    0.54
}
fn default_hip_y() -> f64 {
    0.72
}
fn default_leg() -> String {
    "#fde2cc".to_string()
}
fn default_far_leg() -> String {
    "#e2bc9f".to_string()
}
fn default_boot() -> String {
    "#6b4228".to_string()
}
fn default_far_boot() -> String {
    "#4d2e1b".to_string()
}
fn default_fps() -> u32 {
    10
}

pub fn ensure_characters_dir(data_dir: &Path) -> PathBuf {
    let dir = data_dir.join("characters");
    let _ = fs::create_dir_all(&dir);
    let readme = dir.join("使用说明.txt");
    if !readme.exists() {
        let _ = fs::write(
            &readme,
            "Ledge 自定义二次元展示台角色目录\r\n\
             =====================================\r\n\
             方式 1（零配置）：直接把透明底 .png / .gif / .webp 文件丢进本目录，在设置中点击「重新扫描」即可开关展示。\r\n\
             方式 2（完整角色包）：新建一个子文件夹（如 frieren/），放入 character.json 与透明图片素材。\r\n\
             支持 puppet（骨骼剪纸，自动继承角色专属动作）、spritesheet（精灵帧表）、animated（多状态 GIF/WebP）。\r\n\
             详细协议与 JSON 模板请查看项目文档 docs/custom-characters.md。\r\n",
        );
    }
    dir
}

pub fn scan_custom_packs(data_dir: &Path) -> Vec<CustomCharacterPack> {
    let dir = ensure_characters_dir(data_dir);
    let Ok(entries) = fs::read_dir(&dir) else {
        return Vec::new();
    };

    let mut packs = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            if let Some(pack) = load_folder_pack(&path) {
                packs.push(pack);
            }
        } else if path.is_file() {
            if let Some(pack) = load_loose_media_pack(&path) {
                packs.push(pack);
            }
        }
    }

    packs.sort_by(|a, b| a.name.cmp(&b.name));
    packs
}

fn load_loose_media_pack(file: &Path) -> Option<CustomCharacterPack> {
    let ext = file
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())?;
    let is_anim = matches!(ext.as_str(), "gif" | "webp" | "apng");
    let is_static = matches!(ext.as_str(), "png" | "svg");
    if !is_anim && !is_static {
        return None;
    }

    let data_url = read_image_data_url(file)?;
    let stem = file
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| "custom".to_string());
    let id = format!("file:{}", stem);

    if is_anim {
        let mut state_data_urls = HashMap::new();
        state_data_urls.insert("default".to_string(), data_url);
        Some(CustomCharacterPack {
            id,
            name: stem,
            kind: "animated".to_string(),
            archetype: default_archetype(),
            style: String::new(),
            aura_color: default_aura(),
            signature_fx: default_fx(),
            upper_data_url: None,
            full_data_url: None,
            hip_x: default_hip_x(),
            hip_y: default_hip_y(),
            leg_color: default_leg(),
            far_leg_color: default_far_leg(),
            boot_color: default_boot(),
            far_boot_color: default_far_boot(),
            sheet_data_url: None,
            frame_width: 0,
            frame_height: 0,
            fps: default_fps(),
            sprite_states: HashMap::new(),
            state_data_urls,
            folder_path: file.to_string_lossy().to_string(),
        })
    } else {
        Some(CustomCharacterPack {
            id,
            name: stem,
            kind: "puppet".to_string(),
            archetype: default_archetype(),
            style: String::new(),
            aura_color: default_aura(),
            signature_fx: default_fx(),
            upper_data_url: None,
            full_data_url: Some(data_url),
            hip_x: default_hip_x(),
            hip_y: default_hip_y(),
            leg_color: default_leg(),
            far_leg_color: default_far_leg(),
            boot_color: default_boot(),
            far_boot_color: default_far_boot(),
            sheet_data_url: None,
            frame_width: 0,
            frame_height: 0,
            fps: default_fps(),
            sprite_states: HashMap::new(),
            state_data_urls: HashMap::new(),
            folder_path: file.to_string_lossy().to_string(),
        })
    }
}

fn load_folder_pack(folder: &Path) -> Option<CustomCharacterPack> {
    let manifest_path = folder.join("character.json");
    let raw = fs::read_to_string(&manifest_path).ok()?;
    let cleaned = raw.trim_start_matches('\u{feff}');
    let manifest: PackManifest = serde_json::from_str(cleaned).ok()?;

    let folder_name = folder
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| "custom".to_string());
    let id = manifest
        .id
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| format!("pack:{}", folder_name));
    let name = manifest
        .name
        .filter(|s| !s.trim().is_empty())
        .unwrap_or(folder_name);

    let kind = manifest.kind.to_ascii_lowercase();
    let upper_data_url = manifest
        .upper_image
        .as_deref()
        .and_then(|rel| read_safe_child(folder, rel));
    let full_data_url = manifest
        .full_image
        .as_deref()
        .and_then(|rel| read_safe_child(folder, rel));
    let sheet_data_url = manifest
        .sheet_image
        .as_deref()
        .and_then(|rel| read_safe_child(folder, rel));

    let mut state_data_urls = HashMap::new();
    for (st, rel) in &manifest.states {
        if let Some(url) = read_safe_child(folder, rel) {
            state_data_urls.insert(st.to_ascii_lowercase(), url);
        }
    }

    // Require at least one valid image asset
    if upper_data_url.is_none()
        && full_data_url.is_none()
        && sheet_data_url.is_none()
        && state_data_urls.is_empty()
    {
        return None;
    }

    Some(CustomCharacterPack {
        id,
        name,
        kind,
        archetype: manifest.archetype.to_ascii_lowercase(),
        style: manifest.style.to_ascii_lowercase(),
        aura_color: manifest.aura_color,
        signature_fx: manifest.signature_fx,
        upper_data_url,
        full_data_url,
        hip_x: manifest.hip_x,
        hip_y: manifest.hip_y,
        leg_color: manifest.leg_color,
        far_leg_color: manifest.far_leg_color,
        boot_color: manifest.boot_color,
        far_boot_color: manifest.far_boot_color,
        sheet_data_url,
        frame_width: manifest.frame_width,
        frame_height: manifest.frame_height,
        fps: manifest.fps.clamp(1, 60),
        sprite_states: manifest.sprite_states,
        state_data_urls,
        folder_path: folder.to_string_lossy().to_string(),
    })
}

fn read_safe_child(folder: &Path, rel: &str) -> Option<String> {
    if rel.contains("..") {
        return None;
    }
    let path = folder.join(rel);
    read_image_data_url(&path)
}

fn read_image_data_url(path: &Path) -> Option<String> {
    let meta = fs::metadata(path).ok()?;
    if meta.len() == 0 || meta.len() > MAX_ASSET_BYTES {
        return None;
    }
    let bytes = fs::read(path).ok()?;
    let mime = match path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .as_deref()
    {
        Some("gif") => "image/gif",
        Some("webp") => "image/webp",
        Some("jpg") | Some("jpeg") => "image/jpeg",
        Some("svg") => "image/svg+xml",
        _ => "image/png",
    };
    Some(format!(
        "data:{};base64,{}",
        mime,
        base64::engine::general_purpose::STANDARD.encode(bytes)
    ))
}


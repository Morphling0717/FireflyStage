//! Browser-only local Effect Mod (Folium 1.x / 2.x visualizer mod) ZIP importer,
//! secure static file resolver, and registry store.
//!
//! Security guarantees:
//! - Pure-Rust ZIP extraction with streaming byte limits (defends against zip bombs).
//! - Strict Zip Slip rejection (`..`, absolute paths, Windows drive letters, NUL, backslashes escaping root, symlinks).
//! - Strict extension whitelist (browser-only assets + ESM `.js`/`.mjs`, zero executables/Node scripts).
//! - Rejects any `mod.json` declaring a non-empty `main` field (Node desktop script).
//! - Canonicalized path containment check when serving static files under `/effects/{mod_id}/{*path}`.

use anyhow::{anyhow, bail, Context, Result};
use chrono::Utc;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::io::{Cursor, Read};
use std::path::{Component, Path, PathBuf};
use std::sync::OnceLock;
use uuid::Uuid;

fn registry_lock() -> &'static Mutex<()> {
    static LOCK: OnceLock<Mutex<()>> = OnceLock::new();
    LOCK.get_or_init(|| Mutex::new(()))
}

pub const MAX_ARCHIVE_BYTES: usize = 32 * 1024 * 1024;
pub const MAX_FILES: usize = 200;
pub const MAX_SINGLE_FILE_BYTES: usize = 8 * 1024 * 1024;
pub const MAX_TOTAL_UNCOMPRESSED_BYTES: usize = 32 * 1024 * 1024;

const ALLOWED_EXTENSIONS: &[&str] = &[
    "json", "js", "mjs", "css", "png", "jpg", "jpeg", "webp", "svg", "woff", "woff2", "glsl",
    "vert", "frag", "txt", "md",
];

const RESERVED_MOD_IDS: &[&str] = &["registry", "tmp", "temp", "builtin", "system", "api"];

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EffectModInfo {
    pub id: String,
    pub name: String,
    pub version: String,
    #[serde(default)]
    pub author: String,
    #[serde(default)]
    pub description: String,
    pub client: String,
    #[serde(default)]
    pub preview: Option<String>,
    pub enabled: bool,
    pub revision: i64,
    pub installed_at_ms: i64,
    #[serde(default)]
    pub file_count: usize,
    #[serde(default)]
    pub total_bytes: u64,
    #[serde(default = "default_folium_api")]
    pub folium_api: u32,
    #[serde(default)]
    pub error: Option<String>,
}

fn default_folium_api() -> u32 {
    1
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct EffectModRegistryFile {
    #[serde(default = "default_registry_version")]
    version: u32,
    #[serde(default)]
    mods: Vec<EffectModInfo>,
}

fn default_registry_version() -> u32 {
    1
}

#[derive(Debug, Deserialize)]
struct RawModManifest {
    #[serde(default)]
    folium: Option<u32>,
    #[serde(default)]
    id: Option<String>,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    version: Option<String>,
    #[serde(default)]
    author: Option<String>,
    #[serde(default)]
    description: Option<String>,
    #[serde(default)]
    client: Option<String>,
    #[serde(default)]
    main: Option<serde_json::Value>,
    #[serde(default)]
    preview: Option<String>,
}

pub fn effects_root_dir(data_dir: &Path) -> PathBuf {
    data_dir.join("effects")
}

fn registry_path(data_dir: &Path) -> PathBuf {
    effects_root_dir(data_dir).join("registry.json")
}

pub fn is_valid_mod_id(id: &str) -> bool {
    let bytes = id.as_bytes();
    if bytes.is_empty() || bytes.len() > 49 {
        return false;
    }
    if !matches!(bytes[0], b'a'..=b'z' | b'0'..=b'9') {
        return false;
    }
    if !bytes
        .iter()
        .all(|b| matches!(b, b'a'..=b'z' | b'0'..=b'9' | b'-'))
    {
        return false;
    }
    !RESERVED_MOD_IDS.contains(&id)
}

fn is_ignored_os_junk(segments: &[String]) -> bool {
    if segments.is_empty() {
        return true;
    }
    if segments.iter().any(|s| s == "__MACOSX") {
        return true;
    }
    if let Some(last) = segments.last() {
        let lower = last.to_ascii_lowercase();
        if lower == ".ds_store" || lower == "thumbs.db" || lower == "desktop.ini" {
            return true;
        }
        if last.starts_with("._") {
            return true;
        }
    }
    false
}

/// Validates and normalizes a raw ZIP entry path into clean POSIX segments.
/// Rejects Zip Slip (`..`), absolute paths, Windows drive letters, NUL bytes, and empty traversal hacks.
fn sanitize_zip_entry_path(raw: &str) -> Result<Vec<String>> {
    if raw.contains('\0') {
        bail!("压缩包包含非法路径（含 NUL 字符）");
    }
    if raw.starts_with('/') || raw.starts_with('\\') {
        bail!("安全拦截：压缩包包含绝对路径 `{raw}`");
    }
    let mut segments = Vec::new();
    for part in raw.split(['/', '\\']) {
        if part.is_empty() || part == "." {
            continue;
        }
        if part == ".." {
            bail!("安全拦截：检测到 Zip Slip 目录穿越路径 `{raw}`");
        }
        if part.contains(':') {
            bail!("安全拦截：压缩包包含非法驱动器路径 `{raw}`");
        }
        segments.push(part.to_string());
    }
    Ok(segments)
}

fn extension_lower(path: &str) -> Option<String> {
    Path::new(path)
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
}

fn is_allowed_extensionless_doc(rel_path: &str) -> bool {
    let Some(file_name) = Path::new(rel_path).file_name().and_then(|n| n.to_str()) else {
        return false;
    };
    if file_name.contains('.') {
        return false;
    }
    let upper = file_name.to_ascii_uppercase();
    matches!(
        upper.as_str(),
        "LICENSE" | "NOTICE" | "README" | "COPYING" | "AUTHORS" | "CHANGELOG"
    ) || upper.ends_with("-LICENSE")
        || upper.ends_with("_LICENSE")
        || upper.ends_with("-NOTICE")
        || upper.ends_with("_NOTICE")
}

pub fn mime_for_effect_asset_path(rel_path: &str) -> Option<&'static str> {
    if let Some(ext) = extension_lower(rel_path) {
        return mime_for_effect_asset(&ext);
    }
    if is_allowed_extensionless_doc(rel_path) {
        return Some("text/plain; charset=utf-8");
    }
    None
}

pub fn mime_for_effect_asset(ext_lower: &str) -> Option<&'static str> {
    match ext_lower {
        "js" | "mjs" => Some("application/javascript; charset=utf-8"),
        "json" => Some("application/json; charset=utf-8"),
        "css" => Some("text/css; charset=utf-8"),
        "png" => Some("image/png"),
        "jpg" | "jpeg" => Some("image/jpeg"),
        "webp" => Some("image/webp"),
        "svg" => Some("image/svg+xml"),
        "woff" => Some("font/woff"),
        "woff2" => Some("font/woff2"),
        "glsl" | "vert" | "frag" | "txt" => Some("text/plain; charset=utf-8"),
        "md" => Some("text/markdown; charset=utf-8"),
        _ => None,
    }
}

fn normalize_manifest_rel_path(raw: &str, field_name: &str) -> Result<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        bail!("mod.json 缺少有效的 `{field_name}` 路径");
    }
    let clean = trimmed.trim_start_matches("./").trim_start_matches(".\\");
    let segs = sanitize_zip_entry_path(clean)
        .with_context(|| format!("mod.json 的 `{field_name}` 字段路径不安全: {trimmed}"))?;
    if segs.is_empty() {
        bail!("mod.json 的 `{field_name}` 字段不能为空");
    }
    Ok(segs.join("/"))
}

fn load_registry(data_dir: &Path) -> EffectModRegistryFile {
    let path = registry_path(data_dir);
    let Ok(text) = fs::read_to_string(&path) else {
        return EffectModRegistryFile::default();
    };
    serde_json::from_str(&text).unwrap_or_default()
}

#[cfg(windows)]
fn atomic_replace_file(src: &Path, dst: &Path) -> std::io::Result<()> {
    use std::os::windows::ffi::OsStrExt;

    const MOVEFILE_REPLACE_EXISTING: u32 = 0x1;
    const MOVEFILE_WRITE_THROUGH: u32 = 0x8;

    #[link(name = "kernel32")]
    extern "system" {
        fn MoveFileExW(
            lp_existing_file_name: *const u16,
            lp_new_file_name: *const u16,
            dw_flags: u32,
        ) -> i32;
    }

    let src_w: Vec<u16> = src
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let dst_w: Vec<u16> = dst
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let ok = unsafe {
        MoveFileExW(
            src_w.as_ptr(),
            dst_w.as_ptr(),
            MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
        )
    };
    if ok != 0 {
        Ok(())
    } else {
        Err(std::io::Error::last_os_error())
    }
}

#[cfg(not(windows))]
fn atomic_replace_file(src: &Path, dst: &Path) -> std::io::Result<()> {
    fs::rename(src, dst)
}

fn save_registry(data_dir: &Path, reg: &EffectModRegistryFile) -> Result<()> {
    let root = effects_root_dir(data_dir);
    fs::create_dir_all(&root).context("无法创建 effects 模组目录")?;
    let path = registry_path(data_dir);
    let tmp = root.join(format!(".registry-{}.tmp", Uuid::new_v4().simple()));
    let json = serde_json::to_string_pretty(reg)?;
    fs::write(&tmp, json).context("写入 effects registry 临时文件失败")?;
    if let Err(err) = atomic_replace_file(&tmp, &path) {
        let _ = fs::remove_file(&tmp);
        return Err(err).context("原子替换 effects registry.json 失败");
    }
    Ok(())
}

/// Extract, validate, and install a browser-only Folium visualizer mod ZIP into `{data_dir}/effects/{id}/`.
pub fn import_effect_mod_zip_bytes(data_dir: &Path, zip_bytes: &[u8]) -> Result<EffectModInfo> {
    if zip_bytes.is_empty() {
        bail!("上传的 ZIP 文件为空");
    }
    if zip_bytes.len() > MAX_ARCHIVE_BYTES {
        bail!(
            "压缩包体积超出上限（当前 {:.1} MiB，最大允许 {} MiB）",
            zip_bytes.len() as f64 / (1024.0 * 1024.0),
            MAX_ARCHIVE_BYTES / (1024 * 1024)
        );
    }

    let cursor = Cursor::new(zip_bytes);
    let mut archive = zip::ZipArchive::new(cursor).context("无法解析 ZIP 压缩包，请确认文件完整")?;

    // First pass: sanitize all paths, reject symlinks/traversal, collect non-junk file entries
    struct PendingEntry {
        index: usize,
        segments: Vec<String>,
    }

    let mut pending: Vec<PendingEntry> = Vec::new();
    for i in 0..archive.len() {
        let entry = archive.by_index(i).context("读取 ZIP 条目失败")?;
        if let Some(mode) = entry.unix_mode() {
            if (mode & 0o170000) == 0o120000 {
                bail!("安全拦截：压缩包内禁止包含符号链接 `{}`", entry.name());
            }
        }
        let segments = sanitize_zip_entry_path(entry.name())?;
        if entry.is_dir() || is_ignored_os_junk(&segments) {
            continue;
        }
        if segments.is_empty() {
            continue;
        }
        pending.push(PendingEntry { index: i, segments });
        if pending.len() > MAX_FILES {
            bail!("压缩包内文件数量超出上限（最多允许 {} 个文件）", MAX_FILES);
        }
    }

    if pending.is_empty() {
        bail!("压缩包内没有有效文件");
    }

    // Strip optional single top-level wrapper folder (e.g. `visualizer52hz/mod.json` -> `mod.json`)
    let strip_prefix = {
        let first_top = &pending[0].segments[0];
        let all_nested_under_same_dir = pending
            .iter()
            .all(|p| p.segments.len() >= 2 && &p.segments[0] == first_top);
        let has_root_mod_json = pending
            .iter()
            .any(|p| p.segments.len() == 1 && p.segments[0].eq_ignore_ascii_case("mod.json"));
        all_nested_under_same_dir && !has_root_mod_json
    };

    // Second pass: validate extensions, enforce strict streaming size bounds, read files into memory map
    let mut files: BTreeMap<String, Vec<u8>> = BTreeMap::new();
    let mut total_uncompressed: usize = 0;

    for item in pending {
        let rel_segments = if strip_prefix {
            &item.segments[1..]
        } else {
            &item.segments[..]
        };
        if rel_segments.is_empty() {
            continue;
        }
        let rel_path = rel_segments.join("/");
        let ext = extension_lower(&rel_path).unwrap_or_default();
        let allowed_doc = ext.is_empty() && is_allowed_extensionless_doc(&rel_path);
        if !allowed_doc && !ALLOWED_EXTENSIONS.contains(&ext.as_str()) {
            bail!(
                "安全拦截：不支持的文件类型 `{rel_path}`（仅允许前端脚本、样式、图片、字体、着色器与许可声明文件）"
            );
        }

        let entry = archive.by_index(item.index).context("读取 ZIP 文件内容失败")?;
        let mut buf = Vec::new();
        let mut limited = entry.take((MAX_SINGLE_FILE_BYTES + 1) as u64);
        limited
            .read_to_end(&mut buf)
            .with_context(|| format!("解压文件 `{rel_path}` 失败"))?;
        if allowed_doc && std::str::from_utf8(&buf).is_err() {
            bail!("安全拦截：许可说明文件 `{rel_path}` 必须是纯 UTF-8 文本");
        }
        if buf.len() > MAX_SINGLE_FILE_BYTES {
            bail!(
                "单文件 `{rel_path}` 超出体积上限（最大允许 {} MiB）",
                MAX_SINGLE_FILE_BYTES / (1024 * 1024)
            );
        }
        total_uncompressed = total_uncompressed.saturating_add(buf.len());
        if total_uncompressed > MAX_TOTAL_UNCOMPRESSED_BYTES {
            bail!(
                "模组解压总大小超出上限（最大允许 {} MiB）",
                MAX_TOTAL_UNCOMPRESSED_BYTES / (1024 * 1024)
            );
        }
        files.insert(rel_path, buf);
    }

    // Parse and validate `mod.json`
    let manifest_bytes = files
        .get("mod.json")
        .ok_or_else(|| anyhow!("压缩包根目录缺少 `mod.json` 清单文件"))?;
    let manifest: RawModManifest = serde_json::from_slice(manifest_bytes)
        .context("`mod.json` JSON 格式无效，请检查模组清单")?;

    // CRITICAL: Reject Node desktop backend scripts (`main` field)
    if let Some(main_val) = &manifest.main {
        let has_main = match main_val {
            serde_json::Value::Null => false,
            serde_json::Value::String(s) => !s.trim().is_empty(),
            serde_json::Value::Bool(b) => *b,
            _ => true,
        };
        if has_main {
            bail!("萤幕仅运行浏览器沙盒内的纯前端特效模组，不执行 Node 系统脚本（检测到 mod.json 包含 `main` 字段）");
        }
    }

    let mod_id = manifest
        .id
        .as_deref()
        .map(str::trim)
        .unwrap_or("")
        .to_string();
    if !is_valid_mod_id(&mod_id) {
        bail!(
            "mod.json 的 `id` 无效：`{mod_id}`（仅允许小写字母、数字和连字符 `-`，长度 1~49，且不能以 `-` 开头）"
        );
    }

    let folium_api = manifest.folium.unwrap_or(1);
    if folium_api == 0 || folium_api > 2 {
        bail!("不支持的 Folium 模组 API 版本：`{folium_api}`（仅支持 1 或 2）");
    }

    let client_raw = manifest
        .client
        .as_deref()
        .ok_or_else(|| anyhow!("mod.json 缺少前端入口字段 `client`（例如 `client.mjs`）"))?;
    let client_path = normalize_manifest_rel_path(client_raw, "client")?;
    let client_ext = extension_lower(&client_path).unwrap_or_default();
    if client_ext != "js" && client_ext != "mjs" {
        bail!("mod.json 的 `client` 入口必须是 `.js` 或 `.mjs` 文件：`{client_path}`");
    }
    if !files.contains_key(&client_path) {
        bail!("压缩包中找不到 mod.json 声明的入口文件 `{client_path}`");
    }

    let preview_path = match manifest.preview.as_deref() {
        Some(raw) if !raw.trim().is_empty() => {
            let norm = normalize_manifest_rel_path(raw, "preview")?;
            if files.contains_key(&norm) {
                Some(norm)
            } else {
                None
            }
        }
        _ => None,
    };

    let name = manifest
        .name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(&mod_id)
        .to_string();
    let version = manifest
        .version
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("0.0.0")
        .to_string();
    let author = manifest
        .author
        .as_deref()
        .map(str::trim)
        .unwrap_or("")
        .to_string();
    let description = manifest
        .description
        .as_deref()
        .map(str::trim)
        .unwrap_or("")
        .to_string();

    // Atomic stage & replace under `{data_dir}/effects/{mod_id}`
    let root = effects_root_dir(data_dir);
    fs::create_dir_all(&root).context("创建 effects 目录失败")?;
    let staging_dir = root.join(format!(".staging-{}-{}", mod_id, Uuid::new_v4().simple()));
    fs::create_dir_all(&staging_dir).context("创建临时解压目录失败")?;

    let write_res: Result<()> = (|| {
        for (rel_path, bytes) in &files {
            let dest = staging_dir.join(rel_path);
            if let Some(parent) = dest.parent() {
                fs::create_dir_all(parent)?;
            }
            fs::write(&dest, bytes)?;
        }
        Ok(())
    })();
    if let Err(err) = write_res {
        let _ = fs::remove_dir_all(&staging_dir);
        return Err(err).context("写入解压后的模组文件失败");
    }

    let final_dir = root.join(&mod_id);
    if final_dir.exists() {
        let backup_dir = root.join(format!(".backup-{}-{}", mod_id, Uuid::new_v4().simple()));
        if let Err(err) = fs::rename(&final_dir, &backup_dir) {
            let _ = fs::remove_dir_all(&staging_dir);
            return Err(err).context("替换旧版本模组目录失败（请确认没有程序占用该目录）");
        }
        if let Err(err) = fs::rename(&staging_dir, &final_dir) {
            let _ = fs::rename(&backup_dir, &final_dir);
            let _ = fs::remove_dir_all(&staging_dir);
            return Err(err).context("原子安装新版本模组目录失败");
        }
        let _ = fs::remove_dir_all(&backup_dir);
    } else if let Err(err) = fs::rename(&staging_dir, &final_dir) {
        let _ = fs::remove_dir_all(&staging_dir);
        return Err(err).context("安装模组目录失败");
    }

    // Serialize directory swap + registry read-modify-write so concurrent imports/toggles/deletes
    // can never lose other installed mods.
    let _reg_guard = registry_lock().lock();

    // Update registry preserving previous enabled flag if reinstalling
    let now_ms = Utc::now().timestamp_millis();
    let mut reg = load_registry(data_dir);
    let prev_enabled = reg
        .mods
        .iter()
        .find(|m| m.id == mod_id)
        .map(|m| m.enabled)
        .unwrap_or(true);
    reg.mods.retain(|m| m.id != mod_id);

    let info = EffectModInfo {
        id: mod_id,
        name,
        version,
        author,
        description,
        client: client_path,
        preview: preview_path,
        enabled: prev_enabled,
        revision: now_ms,
        installed_at_ms: now_ms,
        file_count: files.len(),
        total_bytes: total_uncompressed as u64,
        folium_api,
        error: None,
    };
    reg.mods.push(info.clone());
    reg.mods.sort_by(|a, b| a.id.cmp(&b.id));
    save_registry(data_dir, &reg)?;

    Ok(info)
}

pub fn list_effect_mods(data_dir: &Path) -> Vec<EffectModInfo> {
    let _reg_guard = registry_lock().lock();
    let root = effects_root_dir(data_dir);
    let reg = load_registry(data_dir);
    let mut out = Vec::new();
    let mut seen: HashMap<String, bool> = HashMap::new();

    for mut item in reg.mods {
        if !is_valid_mod_id(&item.id) {
            continue;
        }
        let mod_dir = root.join(&item.id);
        let client_file = mod_dir.join(&item.client);
        if !mod_dir.is_dir() {
            // Directory manually deleted by user -> omit from list
            continue;
        }
        if !client_file.is_file() {
            item.error = Some(format!("缺少入口文件 `{}`，请重新导入该模组", item.client));
        } else {
            item.error = None;
        }
        seen.insert(item.id.clone(), true);
        out.push(item);
    }

    out.sort_by(|a, b| a.id.cmp(&b.id));
    out
}

pub fn toggle_effect_mod(data_dir: &Path, id: &str, enabled: bool) -> Result<EffectModInfo> {
    if !is_valid_mod_id(id) {
        bail!("无效的模组 ID：`{id}`");
    }
    let _reg_guard = registry_lock().lock();
    let mut reg = load_registry(data_dir);
    let found = reg
        .mods
        .iter_mut()
        .find(|m| m.id == id)
        .ok_or_else(|| anyhow!("找不到已安装的模组 `{id}`"))?;
    found.enabled = enabled;
    found.revision = Utc::now().timestamp_millis();
    let updated = found.clone();
    save_registry(data_dir, &reg)?;
    Ok(updated)
}

pub fn delete_effect_mod(data_dir: &Path, id: &str) -> Result<()> {
    if !is_valid_mod_id(id) {
        bail!("无效的模组 ID：`{id}`");
    }
    let _reg_guard = registry_lock().lock();
    let mut reg = load_registry(data_dir);
    reg.mods.retain(|m| m.id != id);
    save_registry(data_dir, &reg)?;

    let mod_dir = effects_root_dir(data_dir).join(id);
    if mod_dir.exists() {
        fs::remove_dir_all(&mod_dir).with_context(|| format!("删除模组目录 `{id}` 失败"))?;
    }
    Ok(())
}

/// Safely resolve a read-only static asset path under `{data_dir}/effects/{mod_id}/{rel_path}`.
/// Performs strict lexical + canonicalized filesystem containment checks.
pub fn resolve_effect_mod_file(
    data_dir: &Path,
    mod_id: &str,
    rel_path: &str,
) -> Result<(PathBuf, &'static str)> {
    if !is_valid_mod_id(mod_id) {
        bail!("invalid mod id");
    }
    let trimmed = rel_path.trim_start_matches('/');
    if trimmed.is_empty() || trimmed.contains('\0') || trimmed.contains('\\') {
        bail!("invalid asset path");
    }
    let segments = sanitize_zip_entry_path(trimmed)?;
    if segments.is_empty() {
        bail!("empty asset path");
    }
    let clean_rel = segments.join("/");
    let mime =
        mime_for_effect_asset_path(&clean_rel).ok_or_else(|| anyhow!("disallowed asset path"))?;

    let mod_root = effects_root_dir(data_dir).join(mod_id);
    let canon_root = fs::canonicalize(&mod_root).context("mod not found")?;

    let mut candidate = canon_root.clone();
    for seg in &segments {
        let p = Path::new(seg);
        if p.components().count() != 1 || !matches!(p.components().next(), Some(Component::Normal(_)))
        {
            bail!("invalid path component");
        }
        candidate.push(seg);
    }

    let canon_file = fs::canonicalize(&candidate).context("asset not found")?;
    if !canon_file.starts_with(&canon_root) || !canon_file.is_file() {
        bail!("path escapes mod root");
    }
    Ok((canon_file, mime))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use zip::write::SimpleFileOptions;

    fn make_zip(entries: &[(&str, &[u8])]) -> Vec<u8> {
        let mut buf = Cursor::new(Vec::new());
        {
            let mut zw = zip::ZipWriter::new(&mut buf);
            let opts = SimpleFileOptions::default();
            for (name, data) in entries {
                zw.start_file(*name, opts).unwrap();
                zw.write_all(data).unwrap();
            }
            zw.finish().unwrap();
        }
        buf.into_inner()
    }

    fn temp_data_dir() -> PathBuf {
        let dir = std::env::temp_dir().join(format!("firefly-mod-test-{}", Uuid::new_v4().simple()));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn imports_nested_valid_folium_mod_and_resolves_static_esm() {
        let dir = temp_data_dir();
        let manifest = br#"{
            "folium": 1,
            "id": "visualizer52hz",
            "name": "52Hz",
            "version": "0.1.0",
            "author": "Test",
            "description": "Deep ocean rings",
            "client": "client.mjs",
            "preview": "preview.png"
        }"#;
        let zip_bytes = make_zip(&[
            ("visualizer52hz/mod.json", manifest),
            ("visualizer52hz/client.mjs", b"export default function activate(f) {}"),
            ("visualizer52hz/vendor/helper.mjs", b"export const x = 1;"),
            ("visualizer52hz/vendor/PIXI-LICENSE", b"The MIT License (MIT)\n"),
            ("visualizer52hz/preview.png", b"\x89PNG\r\n\x1a\n"),
            ("__MACOSX/visualizer52hz/._mod.json", b"junk"),
        ]);

        let info = import_effect_mod_zip_bytes(&dir, &zip_bytes).unwrap();
        assert_eq!(info.id, "visualizer52hz");
        assert_eq!(info.name, "52Hz");
        assert_eq!(info.client, "client.mjs");
        assert_eq!(info.preview.as_deref(), Some("preview.png"));
        assert!(info.enabled);
        assert_eq!(info.file_count, 5);

        let listed = list_effect_mods(&dir);
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].id, "visualizer52hz");
        assert!(listed[0].error.is_none());

        let (resolved, mime) = resolve_effect_mod_file(&dir, "visualizer52hz", "vendor/helper.mjs").unwrap();
        assert!(resolved.is_file());
        assert_eq!(mime, "application/javascript; charset=utf-8");

        // Traversal attempt blocked
        assert!(resolve_effect_mod_file(&dir, "visualizer52hz", "../registry.json").is_err());
        assert!(resolve_effect_mod_file(&dir, "../evil", "client.mjs").is_err());

        // Toggle & delete roundtrip
        let disabled = toggle_effect_mod(&dir, "visualizer52hz", false).unwrap();
        assert!(!disabled.enabled);
        delete_effect_mod(&dir, "visualizer52hz").unwrap();
        assert!(list_effect_mods(&dir).is_empty());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn rejects_node_main_script_in_mod_json() {
        let dir = temp_data_dir();
        let manifest = br#"{
            "folium": 1,
            "id": "bad-node-mod",
            "name": "Bad Node Mod",
            "version": "1.0.0",
            "client": "client.mjs",
            "main": "main.mjs"
        }"#;
        let zip_bytes = make_zip(&[
            ("mod.json", manifest),
            ("client.mjs", b"export default function() {}"),
            ("main.mjs", b"import fs from 'fs';"),
        ]);
        let err = import_effect_mod_zip_bytes(&dir, &zip_bytes).unwrap_err();
        let msg = err.to_string();
        assert!(
            msg.contains("不执行 Node 系统脚本"),
            "expected Node rejection message, got: {msg}"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn rejects_zip_slip_and_disallowed_extensions() {
        let dir = temp_data_dir();

        // 1. Zip Slip ../
        let zip_slip = make_zip(&[
            ("../escape.mjs", b"evil"),
            ("mod.json", br#"{"id":"evil","client":"client.mjs"}"#),
        ]);
        let err = import_effect_mod_zip_bytes(&dir, &zip_slip).unwrap_err();
        assert!(err.to_string().contains("Zip Slip"), "got: {err}");

        // 2. Disallowed .exe file
        let exe_zip = make_zip(&[
            ("mod.json", br#"{"id":"exe-mod","client":"client.mjs"}"#),
            ("client.mjs", b"export default function() {}"),
            ("payload.exe", b"MZ..."),
        ]);
        let err = import_effect_mod_zip_bytes(&dir, &exe_zip).unwrap_err();
        assert!(err.to_string().contains("不支持的文件类型"), "got: {err}");

        // 3. Single file > 8 MiB rejected
        let huge = vec![b'a'; MAX_SINGLE_FILE_BYTES + 128];
        let huge_zip = make_zip(&[
            ("mod.json", br#"{"id":"huge-mod","client":"client.mjs"}"#),
            ("client.mjs", &huge),
        ]);
        let err = import_effect_mod_zip_bytes(&dir, &huge_zip).unwrap_err();
        assert!(err.to_string().contains("超出体积上限"), "got: {err}");

        let _ = fs::remove_dir_all(&dir);
    }
}

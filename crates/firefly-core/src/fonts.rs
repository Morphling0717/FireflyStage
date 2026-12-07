//! Cross-platform system installed font family enumeration & safe read-only font file resolution.
//!
//! On Windows:
//! - Enumerates installed families via Win32 GDI `EnumFontFamiliesExW` + OpenType `name` tables
//!   from Windows Registry (`HKLM` + `HKCU` `Fonts`) so long names (>31 chars) are never truncated
//!   and localized Chinese names (`微软雅黑`, `霞鹜文楷`) map bidirectionally to their canonical
//!   English/DirectWrite typographic family names (`Microsoft YaHei`, `LXGW WenKai`).
//! - Resolves servable `.ttf` / `.otf` / `.woff2` font files strictly inside Windows Fonts
//!   directories (`%SystemRoot%\Fonts` and `%LOCALAPPDATA%\Microsoft\Windows\Fonts`) so OBS CEF
//!   and Dual-PC LAN OBS can load pixel-identical `@font-face` glyphs over HTTP.

use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

/// A verified, read-only system font file servable over HTTP `@font-face`.
#[derive(Debug, Clone)]
pub struct ResolvedSystemFont {
    pub path: PathBuf,
    pub content_type: &'static str,
}

/// Resolution metadata returned to `/effect.html` so it can both inject `@font-face` (for `.ttf`/`.otf`/`.woff2`)
/// and append canonical English/CJK DirectWrite family aliases (essential for `.ttc` collections like `msyh.ttc`).
#[derive(Debug, Clone, serde::Serialize)]
pub struct FontResolutionInfo {
    pub family: String,
    pub aliases: Vec<String>,
    pub has_file: bool,
}

#[allow(dead_code)]
const MAX_SERVABLE_FONT_BYTES: u64 = 64 * 1024 * 1024;
#[allow(dead_code)]
const MAX_NAME_TABLE_BYTES: usize = 512 * 1024;

#[allow(dead_code)]
fn font_content_type_for_ext(ext_lower: &str) -> Option<&'static str> {
    match ext_lower {
        "ttf" => Some("font/ttf"),
        "otf" => Some("font/otf"),
        "woff2" => Some("font/woff2"),
        _ => None,
    }
}

/// Pure-Rust OpenType / TrueType / TTC `name` table reader (reads only header + `name` tables,
/// never loads the full font payload into memory). Extracts NameID 1 (Family), 4 (Full), and
/// 16 (Typographic Family) in both English and localized CJK strings.
#[allow(dead_code)]
fn extract_opentype_family_names(path: &Path) -> Vec<String> {
    use std::io::{Read, Seek, SeekFrom};

    let Ok(mut file) = std::fs::File::open(path) else {
        return Vec::new();
    };
    let mut magic = [0u8; 12];
    if file.read_exact(&mut magic).is_err() {
        return Vec::new();
    }

    let sfnt_offsets: Vec<u64> = if &magic[0..4] == b"ttcf" {
        let num_fonts = u32::from_be_bytes([magic[8], magic[9], magic[10], magic[11]]).min(16);
        let mut buf = vec![0u8; (num_fonts as usize) * 4];
        if file.read_exact(&mut buf).is_err() {
            return Vec::new();
        }
        buf.chunks_exact(4)
            .map(|c| u32::from_be_bytes([c[0], c[1], c[2], c[3]]) as u64)
            .collect()
    } else if &magic[0..4] == b"\x00\x01\x00\x00"
        || &magic[0..4] == b"OTTO"
        || &magic[0..4] == b"true"
    {
        vec![0u64]
    } else {
        return Vec::new();
    };

    let mut out = BTreeSet::new();
    for sfnt_off in sfnt_offsets {
        if file.seek(SeekFrom::Start(sfnt_off)).is_err() {
            continue;
        }
        let mut hdr = [0u8; 12];
        if file.read_exact(&mut hdr).is_err() {
            continue;
        }
        let num_tables = u16::from_be_bytes([hdr[4], hdr[5]]).min(128) as usize;
        let mut dir = vec![0u8; num_tables * 16];
        if file.read_exact(&mut dir).is_err() {
            continue;
        }
        let mut name_table: Option<(u64, usize)> = None;
        for rec in dir.chunks_exact(16) {
            if &rec[0..4] == b"name" {
                let off = u32::from_be_bytes([rec[8], rec[9], rec[10], rec[11]]) as u64;
                let len = u32::from_be_bytes([rec[12], rec[13], rec[14], rec[15]]) as usize;
                if len >= 6 && len <= MAX_NAME_TABLE_BYTES {
                    name_table = Some((off, len));
                }
                break;
            }
        }
        let Some((name_off, name_len)) = name_table else {
            continue;
        };
        if file.seek(SeekFrom::Start(name_off)).is_err() {
            continue;
        }
        let mut table = vec![0u8; name_len];
        if file.read_exact(&mut table).is_err() {
            continue;
        }
        let count = u16::from_be_bytes([table[2], table[3]]) as usize;
        let string_off = u16::from_be_bytes([table[4], table[5]]) as usize;
        if string_off >= table.len() {
            continue;
        }
        let max_records = count.min((table.len().saturating_sub(6)) / 12);
        for i in 0..max_records {
            let base = 6 + i * 12;
            let platform_id = u16::from_be_bytes([table[base], table[base + 1]]);
            let encoding_id = u16::from_be_bytes([table[base + 2], table[base + 3]]);
            let name_id = u16::from_be_bytes([table[base + 6], table[base + 7]]);
            let str_len = u16::from_be_bytes([table[base + 8], table[base + 9]]) as usize;
            let rel_off = u16::from_be_bytes([table[base + 10], table[base + 11]]) as usize;
            // NameID 1 = Font Family, 4 = Full Font Name, 16 = Typographic Family
            if !matches!(name_id, 1 | 4 | 16) || str_len == 0 {
                continue;
            }
            let start = string_off.saturating_add(rel_off);
            let end = start.saturating_add(str_len);
            if end > table.len() {
                continue;
            }
            let slice = &table[start..end];
            let decoded = if platform_id == 3 || platform_id == 0 {
                if slice.len() % 2 != 0 {
                    continue;
                }
                let u16s: Vec<u16> = slice
                    .chunks_exact(2)
                    .map(|c| u16::from_be_bytes([c[0], c[1]]))
                    .collect();
                String::from_utf16_lossy(&u16s)
            } else if platform_id == 1 && encoding_id == 0 && slice.is_ascii() {
                String::from_utf8_lossy(slice).into_owned()
            } else {
                continue;
            };
            let cleaned = decoded.trim().trim_matches('\0').trim().to_string();
            if !cleaned.is_empty() && !cleaned.starts_with('@') {
                out.insert(cleaned);
            }
        }
    }
    out.into_iter().collect()
}

#[allow(dead_code)]
fn font_style_rank(path: &Path, reg_name: &str) -> u8 {
    let low_file = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let low_reg = reg_name.to_ascii_lowercase();
    let is_italic = low_file.contains("italic")
        || low_file.ends_with("it")
        || low_file.ends_with('i') && low_file.ends_with("bi")
        || low_reg.contains("italic")
        || low_reg.contains("oblique");
    let is_bold = low_file.contains("bold")
        || low_file.ends_with("bd")
        || low_reg.contains("bold")
        || low_reg.contains("heavy")
        || low_reg.contains("black");
    let is_light = low_file.contains("light") || low_file.contains("thin") || low_reg.contains("light");
    let is_regular = low_file.contains("regular") || low_reg.contains("regular");
    if is_regular && !is_italic && !is_bold {
        0
    } else if !is_italic && !is_bold && !is_light {
        1
    } else if !is_italic && is_light {
        2
    } else if !is_italic {
        3
    } else {
        4
    }
}

#[allow(dead_code)]
#[derive(Default)]
struct SystemFontIndex {
    /// Lowercased family/alias name -> best matching servable font file (`.ttf`/`.otf`/`.woff2`)
    files: HashMap<String, (u8, ResolvedSystemFont)>,
    /// Lowercased family/alias name -> all canonical aliases sharing the same font file(s)
    aliases: HashMap<String, BTreeSet<String>>,
    /// Extra non-truncated names discovered from OpenType `name` tables
    discovered_names: BTreeSet<String>,
}

#[cfg(windows)]
fn allowed_windows_font_roots() -> Vec<PathBuf> {
    let mut roots = Vec::new();
    let sys_root = std::env::var_os("SystemRoot")
        .or_else(|| std::env::var_os("WINDIR"))
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\Windows"));
    let sys_fonts = sys_root.join("Fonts");
    if let Ok(canon) = std::fs::canonicalize(&sys_fonts) {
        roots.push(canon);
    }
    if let Some(local_app) = std::env::var_os("LOCALAPPDATA") {
        let user_fonts = PathBuf::from(local_app)
            .join("Microsoft")
            .join("Windows")
            .join("Fonts");
        if let Ok(canon) = std::fs::canonicalize(&user_fonts) {
            roots.push(canon);
        }
    }
    roots
}

#[cfg(windows)]
fn enumerate_registry_fonts() -> Vec<(String, String)> {
    use std::ffi::c_void;
    use std::os::windows::ffi::OsStrExt;

    const HKEY_CURRENT_USER: isize = -2147483647; // 0x80000001
    const HKEY_LOCAL_MACHINE: isize = -2147483646; // 0x80000002
    const KEY_READ: u32 = 0x20019;
    const REG_SZ: u32 = 1;
    const REG_EXPAND_SZ: u32 = 2;
    const ERROR_SUCCESS: i32 = 0;

    #[link(name = "advapi32")]
    extern "system" {
        fn RegOpenKeyExW(
            hkey: isize,
            lp_sub_key: *const u16,
            ul_options: u32,
            sam_desired: u32,
            phk_result: *mut *mut c_void,
        ) -> i32;
        fn RegEnumValueW(
            hkey: *mut c_void,
            dw_index: u32,
            lp_value_name: *mut u16,
            lpcch_value_name: *mut u32,
            lp_reserved: *mut u32,
            lp_type: *mut u32,
            lp_data: *mut u8,
            lpcb_data: *mut u32,
        ) -> i32;
        fn RegCloseKey(hkey: *mut c_void) -> i32;
    }

    let subkey: Vec<u16> = std::ffi::OsStr::new(r"SOFTWARE\Microsoft\Windows NT\CurrentVersion\Fonts")
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();

    let mut entries = Vec::new();
    for root in [HKEY_LOCAL_MACHINE, HKEY_CURRENT_USER] {
        let mut hkey: *mut c_void = std::ptr::null_mut();
        let status = unsafe { RegOpenKeyExW(root, subkey.as_ptr(), 0, KEY_READ, &mut hkey) };
        if status != ERROR_SUCCESS || hkey.is_null() {
            continue;
        }
        let mut index = 0u32;
        loop {
            let mut name_buf = [0u16; 512];
            let mut name_len = name_buf.len() as u32;
            let mut val_type = 0u32;
            let mut data_buf = [0u8; 1024];
            let mut data_len = data_buf.len() as u32;
            let rc = unsafe {
                RegEnumValueW(
                    hkey,
                    index,
                    name_buf.as_mut_ptr(),
                    &mut name_len,
                    std::ptr::null_mut(),
                    &mut val_type,
                    data_buf.as_mut_ptr(),
                    &mut data_len,
                )
            };
            if rc != ERROR_SUCCESS {
                break;
            }
            index += 1;
            if val_type != REG_SZ && val_type != REG_EXPAND_SZ {
                continue;
            }
            let key_name = String::from_utf16_lossy(&name_buf[..(name_len as usize)])
                .trim()
                .to_string();
            let u16_count = (data_len as usize) / 2;
            let u16_data: Vec<u16> = data_buf[..u16_count * 2]
                .chunks_exact(2)
                .map(|c| u16::from_le_bytes([c[0], c[1]]))
                .take_while(|&c| c != 0)
                .collect();
            let val_path = String::from_utf16_lossy(&u16_data).trim().to_string();
            if !key_name.is_empty() && !val_path.is_empty() {
                entries.push((key_name, val_path));
            }
        }
        unsafe {
            RegCloseKey(hkey);
        }
    }
    entries
}

#[cfg(windows)]
fn clean_registry_font_names(reg_name: &str) -> Vec<String> {
    let trimmed = reg_name
        .split('(')
        .next()
        .unwrap_or(reg_name)
        .trim();
    trimmed
        .split('&')
        .map(|part| part.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect()
}

#[cfg(windows)]
fn system_font_index() -> &'static SystemFontIndex {
    static INDEX: OnceLock<SystemFontIndex> = OnceLock::new();
    INDEX.get_or_init(|| {
        let mut idx = SystemFontIndex::default();
        let roots = allowed_windows_font_roots();
        let default_sys_fonts = roots.first().cloned();

        for (reg_name, raw_val) in enumerate_registry_fonts() {
            let candidate = {
                let p = PathBuf::from(&raw_val);
                if p.is_absolute() {
                    p
                } else if let Some(ref sys_dir) = default_sys_fonts {
                    sys_dir.join(p)
                } else {
                    continue;
                }
            };
            let Ok(canon) = std::fs::canonicalize(&candidate) else {
                continue;
            };
            // Security whitelist: strictly inside Windows system or current-user Fonts dirs
            if !roots.iter().any(|root| canon.starts_with(root)) {
                continue;
            }
            let Ok(meta) = std::fs::metadata(&canon) else {
                continue;
            };
            if !meta.is_file() || meta.len() == 0 || meta.len() > MAX_SERVABLE_FONT_BYTES {
                continue;
            }
            let ext = canon
                .extension()
                .and_then(|e| e.to_str())
                .unwrap_or("")
                .to_ascii_lowercase();
            if !matches!(ext.as_str(), "ttf" | "otf" | "woff2" | "ttc") {
                continue;
            }

            let mut names = BTreeSet::new();
            for n in clean_registry_font_names(&reg_name) {
                names.insert(n);
            }
            for n in extract_opentype_family_names(&canon) {
                idx.discovered_names.insert(n.clone());
                names.insert(n);
            }
            if names.is_empty() {
                continue;
            }

            // Record cross-lingual aliases (e.g. `微软雅黑` <-> `Microsoft YaHei`)
            for n in &names {
                let entry = idx.aliases.entry(n.to_ascii_lowercase()).or_default();
                for alias in &names {
                    entry.insert(alias.clone());
                }
            }

            // Only `.ttf`/`.otf`/`.woff2` are directly servable via Chromium `@font-face`
            if let Some(content_type) = font_content_type_for_ext(&ext) {
                let rank = font_style_rank(&canon, &reg_name);
                let resolved = ResolvedSystemFont {
                    path: canon,
                    content_type,
                };
                for n in &names {
                    let key = n.to_ascii_lowercase();
                    match idx.files.get(&key) {
                        Some((best_rank, _)) if *best_rank <= rank => {}
                        _ => {
                            idx.files.insert(key, (rank, resolved.clone()));
                        }
                    }
                }
            }
        }
        idx
    })
}

/// Resolve an installed system font family name to a verified, whitelisted `.ttf`/`.otf`/`.woff2`
/// file on disk suitable for HTTP `@font-face` serving (returns `None` for `.ttc` collections or
/// non-existent names).
#[cfg(windows)]
pub fn resolve_system_font_file(family: &str) -> Option<ResolvedSystemFont> {
    let clean = family.trim().trim_matches(|c| c == '"' || c == '\'').trim();
    if clean.is_empty() || clean.len() > 128 || clean.contains(['/', '\\', '\0']) {
        return None;
    }
    let idx = system_font_index();
    idx.files
        .get(&clean.to_ascii_lowercase())
        .map(|(_, f)| f.clone())
}

#[cfg(not(windows))]
pub fn resolve_system_font_file(_family: &str) -> Option<ResolvedSystemFont> {
    None
}

/// Return canonical English + CJK DirectWrite family aliases for an installed font family name
/// plus whether a direct `@font-face` file is servable via `/api/fonts/face`.
#[cfg(windows)]
pub fn resolve_font_info(family: &str) -> FontResolutionInfo {
    let clean = family.trim().trim_matches(|c| c == '"' || c == '\'').trim();
    if clean.is_empty() || clean.len() > 128 || clean.contains(['/', '\\', '\0']) {
        return FontResolutionInfo {
            family: String::new(),
            aliases: Vec::new(),
            has_file: false,
        };
    }
    let idx = system_font_index();
    let key = clean.to_ascii_lowercase();
    let has_file = idx.files.contains_key(&key);
    let mut aliases = Vec::new();
    aliases.push(clean.to_string());
    if let Some(set) = idx.aliases.get(&key) {
        // Put ASCII/English DirectWrite names right after the requested name so en-US CEF matches cleanly
        for a in set {
            if a.is_ascii() && !aliases.iter().any(|x| x.eq_ignore_ascii_case(a)) {
                aliases.push(a.clone());
            }
        }
        for a in set {
            if !a.is_ascii() && !aliases.iter().any(|x| x == a) {
                aliases.push(a.clone());
            }
        }
    }
    aliases.truncate(8);
    FontResolutionInfo {
        family: clean.to_string(),
        aliases,
        has_file,
    }
}

#[cfg(not(windows))]
pub fn resolve_font_info(family: &str) -> FontResolutionInfo {
    let clean = family.trim().trim_matches(|c| c == '"' || c == '\'').trim();
    FontResolutionInfo {
        family: clean.to_string(),
        aliases: if clean.is_empty() {
            Vec::new()
        } else {
            vec![clean.to_string()]
        },
        has_file: false,
    }
}

#[cfg(windows)]
pub fn list_system_fonts() -> Vec<String> {
    use std::ffi::c_void;

    const LF_FACESIZE: usize = 32;
    const DEFAULT_CHARSET: u8 = 1;

    #[repr(C)]
    struct LogFontW {
        lf_height: i32,
        lf_width: i32,
        lf_escapement: i32,
        lf_orientation: i32,
        lf_weight: i32,
        lf_italic: u8,
        lf_underline: u8,
        lf_strike_out: u8,
        lf_char_set: u8,
        lf_out_precision: u8,
        lf_clip_precision: u8,
        lf_quality: u8,
        lf_pitch_and_family: u8,
        lf_face_name: [u16; LF_FACESIZE],
    }

    type FontEnumProc = unsafe extern "system" fn(
        lpelfe: *const LogFontW,
        lpntme: *const c_void,
        font_type: u32,
        lparam: isize,
    ) -> i32;

    #[link(name = "user32")]
    extern "system" {
        fn GetDC(hwnd: *mut c_void) -> *mut c_void;
        fn ReleaseDC(hwnd: *mut c_void, hdc: *mut c_void) -> i32;
    }

    #[link(name = "gdi32")]
    extern "system" {
        fn EnumFontFamiliesExW(
            hdc: *mut c_void,
            lp_logfont: *const LogFontW,
            lp_proc: FontEnumProc,
            lparam: isize,
            dw_flags: u32,
        ) -> i32;
    }

    unsafe extern "system" fn callback(
        lpelfe: *const LogFontW,
        _lpntme: *const c_void,
        _font_type: u32,
        lparam: isize,
    ) -> i32 {
        if lpelfe.is_null() || lparam == 0 {
            return 1;
        }
        let set = &mut *(lparam as *mut BTreeSet<String>);
        let raw = &(*lpelfe).lf_face_name;
        let len = raw.iter().position(|&c| c == 0).unwrap_or(raw.len());
        if len > 0 {
            let name = String::from_utf16_lossy(&raw[..len]).trim().to_string();
            // Skip vertical CJK aliases prefixed with '@'
            if !name.is_empty() && !name.starts_with('@') {
                set.insert(name);
            }
        }
        1
    }

    let mut set = BTreeSet::<String>::new();
    let lf = LogFontW {
        lf_height: 0,
        lf_width: 0,
        lf_escapement: 0,
        lf_orientation: 0,
        lf_weight: 0,
        lf_italic: 0,
        lf_underline: 0,
        lf_strike_out: 0,
        lf_char_set: DEFAULT_CHARSET,
        lf_out_precision: 0,
        lf_clip_precision: 0,
        lf_quality: 0,
        lf_pitch_and_family: 0,
        lf_face_name: [0; LF_FACESIZE],
    };

    unsafe {
        let hdc = GetDC(std::ptr::null_mut());
        if !hdc.is_null() {
            EnumFontFamiliesExW(
                hdc,
                &lf,
                callback,
                (&mut set as *mut BTreeSet<String>) as isize,
                0,
            );
            ReleaseDC(std::ptr::null_mut(), hdc);
        }
    }

    // Merge non-truncated OpenType family names (fixes 31-char GDI LF_FACESIZE truncation)
    for name in &system_font_index().discovered_names {
        if !name.is_empty() && !name.starts_with('@') {
            set.insert(name.clone());
        }
    }

    // Put CJK / non-ASCII font family names first (most useful for Chinese streamers),
    // followed by Latin font names, both sorted alphabetically.
    let mut cjk: Vec<String> = Vec::new();
    let mut latin: Vec<String> = Vec::new();
    for name in set {
        if !name.is_ascii() {
            cjk.push(name);
        } else {
            latin.push(name);
        }
    }
    cjk.sort();
    latin.sort_by_key(|s| s.to_ascii_lowercase());
    cjk.extend(latin);
    cjk
}

#[cfg(not(windows))]
pub fn list_system_fonts() -> Vec<String> {
    vec![
        "PingFang SC".into(),
        "Noto Sans CJK SC".into(),
        "Microsoft YaHei UI".into(),
        "Hiragino Sans GB".into(),
        "Source Han Sans SC".into(),
        "sans-serif".into(),
        "serif".into(),
        "monospace".into(),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn enumerates_installed_system_fonts() {
        let fonts = list_system_fonts();
        assert!(!fonts.is_empty(), "Expected at least one system font");
        assert!(
            fonts.iter().all(|f| !f.starts_with('@') && !f.is_empty()),
            "Should filter out @ vertical font aliases"
        );
    }

    #[test]
    fn rejects_path_traversal_and_invalid_font_queries() {
        assert!(resolve_system_font_file("").is_none());
        assert!(resolve_system_font_file("../../Windows/System32/cmd.exe").is_none());
        assert!(resolve_system_font_file("C:\\Windows\\win.ini").is_none());
        assert!(!resolve_font_info("../etc/passwd").has_file);
    }

    #[cfg(windows)]
    #[test]
    fn resolves_windows_standard_fonts_and_aliases() {
        // Arial is a stock Windows .ttf file; Microsoft YaHei is a stock .ttc with CJK/Latin aliases.
        let arial = resolve_system_font_file("Arial");
        assert!(arial.is_some(), "Expected Arial .ttf to resolve on Windows");
        let yahei = resolve_font_info("微软雅黑");
        assert!(
            yahei.aliases.iter().any(|a| a.eq_ignore_ascii_case("Microsoft YaHei")),
            "Expected 微软雅黑 to expose canonical Microsoft YaHei alias, got {:?}",
            yahei.aliases
        );
    }
}

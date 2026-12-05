//! Cross-platform system installed font family enumeration.
//! On Windows, uses zero-dependency Win32 GDI `EnumFontFamiliesExW` so streamers can pick
//! any Chinese or English font installed on their PC (e.g. 微软雅黑, 思源黑体, 霞鹜文楷, 楷体, etc.)
//! directly in OBS Studio Browser Source (which renders on the same host machine).

#[cfg(windows)]
pub fn list_system_fonts() -> Vec<String> {
    use std::collections::BTreeSet;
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

    // Put CJK / non-ASCII font family names first (most useful for Chinese streamers),
    // followed by Latin font names, both sorted alphabetically.
    let mut cjk: Vec<String> = Vec::new();
    let mut latin: Vec<String> = Vec::new();
    for name in set {
        if name.chars().any(|c| !c.is_ascii()) {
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
}

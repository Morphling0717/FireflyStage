//! Pure-Rust PE32 (x86) & PE64 (x64) binary metadata, `.pdata`, and MSVC RTTI vtable resolvers.
//!
//! Operates strictly on read-only byte slices (either an in-memory mapped DLL image read via
//! `ReadProcessMemory` or a raw on-disk PE file) so all algorithms are 100% unit-testable on Linux CI.

use std::collections::HashMap;

#[derive(Debug, Clone, Copy)]
struct PeSection {
    virtual_address: u32,
    raw_offset: u32,
    raw_size: u32,
}

#[derive(Debug, Clone)]
pub struct Pe32Info {
    pub image_base: u32,
    pub size_of_image: u32,
    pub export_dir_rva: u32,
    pub export_dir_size: u32,
    sections: Vec<PeSection>,
    mapped: bool,
}

#[inline]
fn read_u16_le(buf: &[u8], off: usize) -> Option<u16> {
    let b = buf.get(off..off + 2)?;
    Some(u16::from_le_bytes([b[0], b[1]]))
}

#[inline]
fn read_u32_le(buf: &[u8], off: usize) -> Option<u32> {
    let b = buf.get(off..off + 4)?;
    Some(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}

#[inline]
fn read_i32_le(buf: &[u8], off: usize) -> Option<i32> {
    let b = buf.get(off..off + 4)?;
    Some(i32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}

#[inline]
fn read_u64_le(buf: &[u8], off: usize) -> Option<u64> {
    let b = buf.get(off..off + 8)?;
    Some(u64::from_le_bytes([
        b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7],
    ]))
}

#[inline]
fn read_f64_le(buf: &[u8], off: usize) -> Option<f64> {
    let b = buf.get(off..off + 8)?;
    Some(f64::from_le_bytes([
        b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7],
    ]))
}

impl Pe32Info {
    /// Parse a PE32 (`0x010B`, x86 `0x014C`) header.
    ///
    /// Set `mapped = true` when `bytes` was read from live process memory (`RVA == byte offset`),
    /// or `mapped = false` when `bytes` is a raw on-disk file.
    pub fn parse(bytes: &[u8], mapped: bool) -> Option<Self> {
        if bytes.len() < 0x100 || &bytes[0..2] != b"MZ" {
            return None;
        }
        let pe_off = read_u32_le(bytes, 0x3C)? as usize;
        if bytes.get(pe_off..pe_off + 4)? != b"PE\0\0" {
            return None;
        }
        let machine = read_u16_le(bytes, pe_off + 4)?;
        if machine != 0x014C {
            return None;
        }
        let num_sections = read_u16_le(bytes, pe_off + 6)? as usize;
        let opt_size = read_u16_le(bytes, pe_off + 20)? as usize;
        let opt_off = pe_off + 24;
        let opt_magic = read_u16_le(bytes, opt_off)?;
        if opt_magic != 0x010B || opt_size < 104 {
            return None;
        }
        let image_base = read_u32_le(bytes, opt_off + 28)?;
        let size_of_image = read_u32_le(bytes, opt_off + 56)?;
        let export_dir_rva = read_u32_le(bytes, opt_off + 96)?;
        let export_dir_size = read_u32_le(bytes, opt_off + 100)?;

        let sec_off = opt_off + opt_size;
        let mut sections = Vec::with_capacity(num_sections.min(64));
        for i in 0..num_sections.min(64) {
            let o = sec_off + i * 40;
            if o + 40 > bytes.len() {
                break;
            }
            sections.push(PeSection {
                virtual_address: read_u32_le(bytes, o + 12)?,
                raw_size: read_u32_le(bytes, o + 16)?,
                raw_offset: read_u32_le(bytes, o + 20)?,
            });
        }

        Some(Self {
            image_base,
            size_of_image,
            export_dir_rva,
            export_dir_size,
            sections,
            mapped,
        })
    }

    /// Translate an RVA into a byte offset within `bytes`.
    pub fn rva_to_offset(&self, rva: u32, buf_len: usize) -> Option<usize> {
        if self.mapped {
            let off = rva as usize;
            return (off < buf_len).then_some(off);
        }
        for s in &self.sections {
            // For raw on-disk PE files, only `raw_size` bytes exist in the file; extending to
            // `virtual_size` (BSS tail) could alias into the next section's raw bytes.
            let span = s.raw_size;
            if rva >= s.virtual_address && rva < s.virtual_address.saturating_add(span) {
                let off = s.raw_offset.saturating_add(rva - s.virtual_address) as usize;
                return (off < buf_len).then_some(off);
            }
        }
        None
    }

    /// Translate a byte offset within `bytes` back to an RVA.
    pub fn offset_to_rva(&self, off: usize) -> Option<u32> {
        if self.mapped {
            return u32::try_from(off).ok();
        }
        let off32 = u32::try_from(off).ok()?;
        for s in &self.sections {
            if off32 >= s.raw_offset && off32 < s.raw_offset.saturating_add(s.raw_size) {
                return Some(s.virtual_address.saturating_add(off32 - s.raw_offset));
            }
        }
        None
    }

    /// Parse all named exports as `name -> function_rva`.
    pub fn parse_exports(&self, bytes: &[u8]) -> HashMap<String, u32> {
        let mut out = HashMap::new();
        if self.export_dir_rva == 0 {
            return out;
        }
        let Some(eo) = self.rva_to_offset(self.export_dir_rva, bytes.len()) else {
            return out;
        };
        let (Some(n_funcs), Some(n_names), Some(addr_funcs), Some(addr_names), Some(addr_ords)) = (
            read_u32_le(bytes, eo + 20),
            read_u32_le(bytes, eo + 24),
            read_u32_le(bytes, eo + 28),
            read_u32_le(bytes, eo + 32),
            read_u32_le(bytes, eo + 36),
        ) else {
            return out;
        };
        let (Some(fo), Some(no), Some(oo)) = (
            self.rva_to_offset(addr_funcs, bytes.len()),
            self.rva_to_offset(addr_names, bytes.len()),
            self.rva_to_offset(addr_ords, bytes.len()),
        ) else {
            return out;
        };

        let max_names = (n_names as usize).min(4096);
        for i in 0..max_names {
            let Some(name_rva) = read_u32_le(bytes, no + i * 4) else {
                break;
            };
            let Some(name_off) = self.rva_to_offset(name_rva, bytes.len()) else {
                continue;
            };
            let Some(nul_rel) = bytes[name_off..].iter().take(256).position(|&b| b == 0) else {
                continue;
            };
            let Ok(name) = std::str::from_utf8(&bytes[name_off..name_off + nul_rel]) else {
                continue;
            };
            let Some(ord_idx) = read_u16_le(bytes, oo + i * 2) else {
                continue;
            };
            if (ord_idx as u32) >= n_funcs {
                continue;
            }
            if let Some(fn_rva) = read_u32_le(bytes, fo + (ord_idx as usize) * 4) {
                out.insert(name.to_string(), fn_rva);
            }
        }
        out
    }
}

/// Zero-hardcoded resolver for `KSongsLyric.dll`'s `LyricHost` runtime vtable VA.
///
/// Follows the exact compiler pattern verified against `WeSing v2.21.176.196`:
/// 1. Locate exported `CreateLyricHost` RVA from PE32 export table.
/// 2. Follow the first relative `CALL` (`0xE8 rel32`) within the first 64 bytes into the `LyricHost` constructor.
/// 3. Inside the constructor (first 96 bytes), find `mov dword ptr [edi], imm32` (`C7 07 <vtable_va>`)
///    (or fallback `C7 06` / `C7 01` / `C7 00` if register allocation shifts in future builds)
///    whose target VA lies within `[live_base, live_base + size_of_image)`.
///
/// Works identically on both live ASLR-relocated memory images (`mapped = true`, `live_base = module_base`)
/// and raw disk DLLs (`mapped = false`, `live_base = pe.image_base`).
pub fn resolve_wesing_lyric_host_vtable_va(
    bytes: &[u8],
    live_base: u32,
    mapped: bool,
) -> Option<u32> {
    let pe = Pe32Info::parse(bytes, mapped)?;
    let exports = pe.parse_exports(bytes);
    let create_rva = *exports.get("CreateLyricHost")?;
    let create_off = pe.rva_to_offset(create_rva, bytes.len())?;

    let code_end = (create_off + 64).min(bytes.len());
    let code = &bytes[create_off..code_end];
    let img_end = live_base.saturating_add(pe.size_of_image.max(bytes.len() as u32));

    // Try every `0xE8 rel32` CALL in `CreateLyricHost` (the constructor is the first one in v2.21)
    let mut scan_pos = 0usize;
    while scan_pos + 5 <= code.len() {
        if code[scan_pos] == 0xE8 {
            if let Some(rel) = read_i32_le(code, scan_pos + 1) {
                let next_rva = create_rva.wrapping_add((scan_pos + 5) as u32);
                let target_rva = next_rva.wrapping_add(rel as u32);
                if let Some(ctor_off) = pe.rva_to_offset(target_rva, bytes.len()) {
                    let ctor_end = (ctor_off + 96).min(bytes.len());
                    let ctor = &bytes[ctor_off..ctor_end];
                    // Prefer `C7 07 <va>` (`mov dword ptr [edi], vtable`), with register fallbacks
                    for opcode in [0x07u8, 0x06, 0x01, 0x00] {
                        let mut j = 0usize;
                        while j + 6 <= ctor.len() {
                            if ctor[j] == 0xC7 && ctor[j + 1] == opcode {
                                if let Some(va) = read_u32_le(ctor, j + 2) {
                                    if va >= live_base && va < img_end {
                                        return Some(va);
                                    }
                                }
                            }
                            j += 1;
                        }
                    }
                }
            }
        }
        scan_pos += 1;
    }
    None
}

/// Zero-hardcoded MSVC 32-bit RTTI vtable resolver (e.g. `b".?AVCAudioDecodeForPCM@@\0"`).
///
/// In 32-bit MSVC RTTI (`signature == 0`):
/// - `TypeDescriptor { pVFTable: u32, spare: u32, name: [u8] }` -> `td_va = live_base + (name_rva - 8)`
/// - `RTTICompleteObjectLocator { sig=0, offset=0, cd_offset=0, pTypeDescriptor=td_va, pClassDescriptor }`
/// - Vtable meta-slot right before `vtable[0]` points to `col_va` -> `vtable_va = meta_va + 4`.
pub fn find_msvc32_rtti_vtable_va(
    bytes: &[u8],
    live_base: u32,
    mapped: bool,
    mangled_type_name: &[u8],
) -> Option<u32> {
    if mangled_type_name.is_empty() || bytes.len() < 64 {
        return None;
    }
    let pe = Pe32Info::parse(bytes, mapped)?;
    let img_end = live_base.saturating_add(pe.size_of_image.max(bytes.len() as u32));
    let mut name_pos = 0usize;
    while let Some(name_rel) = find_subslice(&bytes[name_pos..], mangled_type_name) {
        let name_off = name_pos + name_rel;
        name_pos = name_off + 1;
        if name_off < 8 {
            continue;
        }
        let Some(td_rva) = pe.offset_to_rva(name_off - 8) else {
            continue;
        };
        let td_va = live_base.wrapping_add(td_rva);
        let td_pat = td_va.to_le_bytes();

        // Scan for RTTICompleteObjectLocator with `pTypeDescriptor == td_va` at +12
        let mut pos = 0usize;
        while pos + 4 <= bytes.len() {
            let Some(rel) = find_subslice(&bytes[pos..], &td_pat) else {
                break;
            };
            let hit = pos + rel;
            if hit >= 12 && hit + 8 <= bytes.len() {
                let col_off = hit - 12;
                let sig = read_u32_le(bytes, col_off).unwrap_or(u32::MAX);
                let offset = read_u32_le(bytes, col_off + 4).unwrap_or(u32::MAX);
                let cd_off = read_u32_le(bytes, col_off + 8).unwrap_or(u32::MAX);
                if sig == 0 && offset == 0 && cd_off == 0 {
                    if let Some(col_rva) = pe.offset_to_rva(col_off) {
                        let col_va = live_base.wrapping_add(col_rva);
                        let col_pat = col_va.to_le_bytes();
                        let mut mpos = 0usize;
                        while let Some(mrel) = find_subslice(&bytes[mpos..], &col_pat) {
                            let meta_off = mpos + mrel;
                            mpos = meta_off + 1;
                            if !meta_off.is_multiple_of(4) {
                                continue;
                            }
                            // Verify vtable[0] points inside module address space
                            let first_fn = read_u32_le(bytes, meta_off + 4).unwrap_or(0);
                            if first_fn < live_base || first_fn >= img_end {
                                continue;
                            }
                            if let Some(meta_rva) = pe.offset_to_rva(meta_off) {
                                return Some(live_base.wrapping_add(meta_rva).wrapping_add(4));
                            }
                        }
                    }
                }
            }
            pos = hit + 1;
        }
    }
    None
}

fn find_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || needle.len() > haystack.len() {
        return None;
    }
    haystack.windows(needle.len()).position(|w| w == needle)
}

#[derive(Debug, Clone, Copy)]
pub struct Pe64Section {
    pub name: [u8; 8],
    pub virtual_size: u32,
    pub virtual_address: u32,
    pub raw_size: u32,
    pub raw_offset: u32,
}

impl Pe64Section {
    pub fn name_str(&self) -> &str {
        let end = self.name.iter().position(|&b| b == 0).unwrap_or(self.name.len());
        std::str::from_utf8(&self.name[..end]).unwrap_or("")
    }

    pub fn contains_rva(&self, rva: u32) -> bool {
        let span = self.virtual_size.max(self.raw_size);
        rva >= self.virtual_address && rva < self.virtual_address.saturating_add(span)
    }
}

#[derive(Debug, Clone)]
pub struct Pe64Info {
    pub image_base: u64,
    pub size_of_image: u32,
    pub sections: Vec<Pe64Section>,
    pub mapped: bool,
}

impl Pe64Info {
    /// Parse a PE32+ (`0x020B`, AMD64 `0x8664`) header.
    ///
    /// Set `mapped = true` when `bytes` was read from live process memory (`RVA == byte offset`),
    /// or `mapped = false` when `bytes` is a raw on-disk PE64 file.
    pub fn parse(bytes: &[u8], mapped: bool) -> Option<Self> {
        if bytes.len() < 0x100 || &bytes[0..2] != b"MZ" {
            return None;
        }
        let pe_off = read_u32_le(bytes, 0x3C)? as usize;
        if bytes.get(pe_off..pe_off + 4)? != b"PE\0\0" {
            return None;
        }
        let machine = read_u16_le(bytes, pe_off + 4)?;
        if machine != 0x8664 {
            return None;
        }
        let num_sections = read_u16_le(bytes, pe_off + 6)? as usize;
        let opt_size = read_u16_le(bytes, pe_off + 20)? as usize;
        let opt_off = pe_off + 24;
        let opt_magic = read_u16_le(bytes, opt_off)?;
        if opt_magic != 0x020B || opt_size < 112 {
            return None;
        }
        let image_base = read_u64_le(bytes, opt_off + 24)?;
        let size_of_image = read_u32_le(bytes, opt_off + 56)?;

        let sec_off = opt_off + opt_size;
        let mut sections = Vec::with_capacity(num_sections.min(64));
        for i in 0..num_sections.min(64) {
            let o = sec_off + i * 40;
            if o + 40 > bytes.len() {
                break;
            }
            let mut name = [0u8; 8];
            name.copy_from_slice(&bytes[o..o + 8]);
            sections.push(Pe64Section {
                name,
                virtual_size: read_u32_le(bytes, o + 8)?,
                virtual_address: read_u32_le(bytes, o + 12)?,
                raw_size: read_u32_le(bytes, o + 16)?,
                raw_offset: read_u32_le(bytes, o + 20)?,
            });
        }

        Some(Self {
            image_base,
            size_of_image,
            sections,
            mapped,
        })
    }

    pub fn section(&self, name: &str) -> Option<&Pe64Section> {
        self.sections.iter().find(|s| s.name_str() == name)
    }

    /// Return `(base_file_offset, byte_len)` for `sec` clamped safely to `buf_len`.
    pub fn section_range(&self, sec: &Pe64Section, buf_len: usize) -> Option<(usize, usize)> {
        let (start, len) = if self.mapped {
            (sec.virtual_address as usize, sec.virtual_size as usize)
        } else {
            (sec.raw_offset as usize, sec.raw_size as usize)
        };
        if start >= buf_len || len == 0 {
            return None;
        }
        Some((start, len.min(buf_len - start)))
    }

    pub fn rva_to_offset(&self, rva: u32, buf_len: usize) -> Option<usize> {
        if self.mapped {
            let off = rva as usize;
            return (off < buf_len).then_some(off);
        }
        for s in &self.sections {
            if rva >= s.virtual_address && rva < s.virtual_address.saturating_add(s.raw_size) {
                let off = s.raw_offset.saturating_add(rva - s.virtual_address) as usize;
                return (off < buf_len).then_some(off);
            }
        }
        None
    }

    pub fn offset_to_rva(&self, off: usize) -> Option<u32> {
        if self.mapped {
            return u32::try_from(off).ok();
        }
        let off32 = u32::try_from(off).ok()?;
        for s in &self.sections {
            if off32 >= s.raw_offset && off32 < s.raw_offset.saturating_add(s.raw_size) {
                return Some(s.virtual_address.saturating_add(off32 - s.raw_offset));
            }
        }
        None
    }

    /// Binary-search `.pdata` (`RUNTIME_FUNCTION`) for exact `(begin_rva, end_rva)` enclosing `rva`.
    pub fn find_function_bounds(&self, bytes: &[u8], rva: u32) -> Option<(u32, u32)> {
        let pdata = self.section(".pdata")?;
        let (start, raw_len) = self.section_range(pdata, bytes.len())?;
        // `.pdata` raw_size is file-aligned with zero-padding tail; use virtual_size when present.
        let eff_len = if pdata.virtual_size > 0 {
            (pdata.virtual_size as usize).min(raw_len)
        } else {
            raw_len
        };
        let count = eff_len / 12;
        if count == 0 {
            return None;
        }
        let mut lo = 0usize;
        let mut hi = count;
        while lo < hi {
            let mid = lo + (hi - lo) / 2;
            let off = start + mid * 12;
            let begin = read_u32_le(bytes, off)?;
            let end = read_u32_le(bytes, off + 4)?;
            if begin == 0 && end == 0 {
                // Zero-padded tail entry -> search left half
                hi = mid;
            } else if rva < begin {
                hi = mid;
            } else if rva >= end {
                lo = mid + 1;
            } else if end > begin {
                return Some((begin, end));
            } else {
                return None;
            }
        }
        None
    }

    /// Zero-hardcoded MSVC 64-bit RTTI vtable RVA resolver (e.g. `b".?AVMAudioPlayer@player@@\0"`).
    ///
    /// In 64-bit MSVC RTTI (`signature == 1`):
    /// - `TypeDescriptor { pVFTable: u64, spare: u64, name: [u8] }` -> `td_rva = name_rva - 0x10`
    /// - `RTTICompleteObjectLocator { sig=1, offset=0, cd_offset=0, pTypeDescriptor_rva, pClassDescriptor_rva, pSelf_rva }`
    /// - Vtable meta-slot right before `vtable[0]` holds `va_base + col_rva` -> `vtable_rva = meta_rva + 8`.
    pub fn find_msvc64_rtti_vtable_rva(
        &self,
        bytes: &[u8],
        mangled_type_name: &[u8],
        va_base: u64,
    ) -> Option<u32> {
        if mangled_type_name.is_empty() || bytes.len() < 0x100 {
            return None;
        }
        let text = self.section(".text")?;
        let rdata = self.section(".rdata")?;
        let (rs, rlen) = self.section_range(rdata, bytes.len())?;
        let rdata_slice = &bytes[rs..rs + rlen];

        // MSVC places TypeDescriptors in `.data` (or `.rdata` in some builds); prefer `.data` then full scan.
        let search_ranges: Vec<(usize, usize)> = match self.section(".data").and_then(|d| self.section_range(d, bytes.len())) {
            Some(dr) => vec![dr, (rs, rlen)],
            None => vec![(0, bytes.len())],
        };

        for (seg_start, seg_len) in search_ranges {
            let seg = &bytes[seg_start..seg_start + seg_len];
            let mut pos = 0usize;
            while let Some(rel) = find_subslice(&seg[pos..], mangled_type_name) {
                let name_off = seg_start + pos + rel;
                pos += rel + 1;
                let Some(name_rva) = self.offset_to_rva(name_off) else {
                    continue;
                };
                let Some(td_rva) = name_rva.checked_sub(0x10) else {
                    continue;
                };
                let td_pat = td_rva.to_le_bytes();

                let mut cpos = 12usize;
                while cpos + 12 <= rdata_slice.len() {
                    let Some(crel) = find_subslice(&rdata_slice[cpos..], &td_pat) else {
                        break;
                    };
                    let hit = cpos + crel;
                    cpos = hit + 1;
                    let col_rel = hit - 12;
                    if (col_rel & 3) != 0 {
                        continue;
                    }
                    let col_off = rs + col_rel;
                    let sig = read_u32_le(bytes, col_off).unwrap_or(u32::MAX);
                    let offset = read_u32_le(bytes, col_off + 4).unwrap_or(u32::MAX);
                    let cd_off = read_u32_le(bytes, col_off + 8).unwrap_or(u32::MAX);
                    if sig != 1 || offset != 0 || cd_off != 0 {
                        continue;
                    }
                    let Some(col_rva) = self.offset_to_rva(col_off) else {
                        continue;
                    };
                    let col_va = va_base.wrapping_add(col_rva as u64);
                    let col_pat = col_va.to_le_bytes();

                    let mut mpos = 0usize;
                    while mpos + 16 <= rdata_slice.len() {
                        let Some(mrel) = find_subslice(&rdata_slice[mpos..], &col_pat) else {
                            break;
                        };
                        let meta_rel = mpos + mrel;
                        mpos = meta_rel + 1;
                        if (meta_rel & 7) != 0 {
                            continue;
                        }
                        let meta_off = rs + meta_rel;
                        let first_fn_va = read_u64_le(bytes, meta_off + 8).unwrap_or(0);
                        let Some(first_fn_rva) =
                            first_fn_va.checked_sub(va_base).and_then(|d| u32::try_from(d).ok())
                        else {
                            continue;
                        };
                        if !text.contains_rva(first_fn_rva) {
                            continue;
                        }
                        if let Some(meta_rva) = self.offset_to_rva(meta_off) {
                            return Some(meta_rva.wrapping_add(8));
                        }
                    }
                }
            }
        }
        None
    }
}

/// Dynamically resolved, zero-hardcoded memory layout for NetEase CloudMusic PC x64's native
/// `audio::AudioPlayer` engine inside `cloudmusic.dll`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NetEaseAudioClockLayout {
    /// Static singleton RVA of `audio::AudioPlayer` inside `cloudmusic.dll` (`.data`).
    pub singleton_rva: u32,
    /// Expected vtable RVA at `*(AudioPlayer + 0)` for live runtime sanity verification.
    pub audio_player_vtable_rva: u32,
    /// Offset of `i32 state` inside `AudioPlayer` (`1` = Playing, `2` = Paused, `0` = Idle).
    pub state_off: u32,
    /// Offset of `f64 start_offset_secs` inside `AudioPlayer`.
    pub start_offset_off: u32,
    /// Offset of `f64 duration_secs` inside `AudioPlayer`.
    pub duration_off: u32,
    /// Offset of `AudioStream*` (`unique_ptr` raw pointer) inside `AudioPlayer`.
    pub stream_ptr_off: u32,
    /// Offset of `AudioDeviceGlue*` (`unique_ptr` raw pointer) inside `AudioPlayer`.
    pub dev_glue_ptr_off: u32,
    /// Offset of concrete `IAudioDevice*` (`DirectSound` / `Wasapi` / `WaveOut`) inside `AudioDeviceGlue`.
    pub dev_impl_ptr_off: u32,
    /// Offset of `i64 seek_base_ms` inside `AudioStreamMedia` (`*audio_stream_`).
    pub media_seek_ms_off: u32,
    /// Optional offset of `i64 last_pos_ms` inside `AudioStreamMedia` (cross-driver fallback incl. WaveOut).
    pub media_last_pos_ms_off: Option<u32>,
    /// Pre-resolved `(device_vtable_rva, clock_us_field_off)` table for `DirectSound` & `Wasapi`.
    pub device_clock_offsets: Vec<(u32, u32)>,
}

/// Extract `mov rax, [rax|rcx + disp]` field displacement from a tiny getter function (<= 180 bytes).
fn parse_small_getter_field_offset(pe: &Pe64Info, bytes: &[u8], fn_rva: u32) -> Option<u32> {
    let (fs, fe) = pe.find_function_bounds(bytes, fn_rva)?;
    let len = (fe - fs) as usize;
    if len == 0 || len > 180 {
        return None;
    }
    let fo = pe.rva_to_offset(fs, bytes.len())?;
    let code = bytes.get(fo..fo + len)?;
    let mut found = None;
    let mut i = 0usize;
    while i < code.len() {
        // `48 8B 80/81 <disp32>` -> `mov rax, [rax|rcx + disp32]`
        if i + 7 <= code.len()
            && code[i] == 0x48
            && code[i + 1] == 0x8B
            && (code[i + 2] == 0x80 || code[i + 2] == 0x81)
        {
            if let Some(d) = read_u32_le(code, i + 3) {
                if d > 0 && d < 0x2000 {
                    found = Some(d);
                }
            }
        }
        // `48 8B 40/41 <disp8>` -> `mov rax, [rax|rcx + disp8]`
        if i + 4 <= code.len()
            && code[i] == 0x48
            && code[i + 1] == 0x8B
            && (code[i + 2] == 0x40 || code[i + 2] == 0x41)
        {
            let d = code[i + 3] as u32;
            if d > 0 && d < 0x100 {
                found = Some(d);
            }
        }
        i += 1;
    }
    found
}

/// Collect relative `CALL` (`0xE8`) and tail `JMP` (`0xE9`) targets inside `[fs, fe)` pointing into `.text`.
fn collect_text_rel_calls(
    pe: &Pe64Info,
    bytes: &[u8],
    text: &Pe64Section,
    fs: u32,
    fe: u32,
    include_jmp: bool,
) -> Vec<(usize, u32)> {
    let mut out = Vec::new();
    let Some(fo) = pe.rva_to_offset(fs, bytes.len()) else {
        return out;
    };
    let len = (fe.saturating_sub(fs)) as usize;
    let Some(code) = bytes.get(fo..fo + len) else {
        return out;
    };
    for i in 0..code.len().saturating_sub(4) {
        let op = code[i];
        if op == 0xE8 || (include_jmp && op == 0xE9) {
            if let Some(rel) = read_i32_le(code, i + 1) {
                let next_rva = fs.wrapping_add((i + 5) as u32);
                let tgt = next_rva.wrapping_add(rel as u32);
                if text.contains_rva(tgt) {
                    out.push((i, tgt));
                }
            }
        }
    }
    out
}

/// Zero-hardcoded dynamic resolver for NetEase CloudMusic PC x64 (`cloudmusic.dll` PE64).
///
/// Works identically on raw on-disk `cloudmusic.dll` (`mapped = false`) and live mapped images
/// (`mapped = true`, `va_base = live_module_base`). Returns `None` cleanly on unsupported binaries
/// (such as legacy 32-bit v2.x clients) so callers fall back seamlessly to GSMTC local timing.
pub fn resolve_netease_audio_clock_layout(
    bytes: &[u8],
    mapped: bool,
    va_base_override: Option<u64>,
) -> Option<NetEaseAudioClockLayout> {
    let pe = Pe64Info::parse(bytes, mapped)?;
    let va_base = va_base_override.unwrap_or(pe.image_base);
    let text = *pe.section(".text")?;
    let data = *pe.section(".data")?;

    // 1. Locate `MAudioPlayer@player` and `AudioPlayer@audio` vtables via MSVC x64 RTTI
    let ma_vt_rva = pe.find_msvc64_rtti_vtable_rva(bytes, b".?AVMAudioPlayer@player@@\0", va_base)?;
    let ap_vt_rva = pe.find_msvc64_rtti_vtable_rva(bytes, b".?AVAudioPlayer@audio@@\0", va_base)?;

    // 2. Scan `MAudioPlayer` vtable slots:
    //    - Most frequent 1st call target = `AudioPlayer::GetInstance()`
    //    - Unique 2nd call target containing `divsd xmm0, [1000.0]` = `AudioPlayer::GetProgress()`
    let ma_vt_off = pe.rva_to_offset(ma_vt_rva, bytes.len())?;
    let mut first_call_votes: HashMap<u32, usize> = HashMap::new();
    let mut second_calls: Vec<u32> = Vec::new();
    for idx in 0..48usize {
        let Some(fn_va) = read_u64_le(bytes, ma_vt_off + idx * 8) else {
            break;
        };
        let Some(fn_rva) = fn_va.checked_sub(va_base).and_then(|d| u32::try_from(d).ok()) else {
            break;
        };
        if !text.contains_rva(fn_rva) {
            break;
        }
        let Some((s, e)) = pe.find_function_bounds(bytes, fn_rva) else {
            continue;
        };
        let calls = collect_text_rel_calls(&pe, bytes, &text, s, e, true);
        if let Some(&(_, first)) = calls.first() {
            *first_call_votes.entry(first).or_insert(0) += 1;
        }
        if let Some(&(_, second)) = calls.get(1) {
            second_calls.push(second);
        }
    }
    let get_inst_rva = first_call_votes
        .into_iter()
        .max_by_key(|&(_, count)| count)
        .filter(|&(_, count)| count >= 2)
        .map(|(rva, _)| rva)?;

    // 3. Inside `AudioPlayer::GetInstance()`, last `LEA rax, [rip + disp32]` into `.data` = static singleton RVA
    let (gi_s, gi_e) = pe.find_function_bounds(bytes, get_inst_rva)?;
    let gi_off = pe.rva_to_offset(gi_s, bytes.len())?;
    let gi_code = bytes.get(gi_off..gi_off + (gi_e - gi_s) as usize)?;
    let mut singleton_rva = None;
    for i in 0..gi_code.len().saturating_sub(6) {
        if gi_code[i] == 0x48 && gi_code[i + 1] == 0x8D && gi_code[i + 2] == 0x05 {
            if let Some(disp) = read_i32_le(gi_code, i + 3) {
                let tgt = gi_s.wrapping_add((i + 7) as u32).wrapping_add(disp as u32);
                if data.contains_rva(tgt) {
                    singleton_rva = Some(tgt);
                }
            }
        }
    }
    let singleton_rva = singleton_rva?;

    // 4. Find `AudioPlayer::GetProgress()` via `divsd xmm0, [rip + disp32]` dividing by `1000.0`
    let mut prog_found: Option<(u32, u32, usize)> = None;
    for cand in second_calls {
        let Some((cs, ce)) = pe.find_function_bounds(bytes, cand) else {
            continue;
        };
        let Some(co) = pe.rva_to_offset(cs, bytes.len()) else {
            continue;
        };
        let Some(code) = bytes.get(co..co + (ce - cs) as usize) else {
            continue;
        };
        for i in 0..code.len().saturating_sub(7) {
            if code[i] == 0xF2 && code[i + 1] == 0x0F && code[i + 2] == 0x5E && code[i + 3] == 0x05
            {
                if let Some(disp) = read_i32_le(code, i + 4) {
                    let const_rva = cs.wrapping_add((i + 8) as u32).wrapping_add(disp as u32);
                    if let Some(const_off) = pe.rva_to_offset(const_rva, bytes.len()) {
                        if read_f64_le(bytes, const_off)
                            .is_some_and(|v| (v - 1000.0).abs() < 1e-6)
                        {
                            prog_found = Some((cs, ce, i));
                            break;
                        }
                    }
                }
            }
        }
        if prog_found.is_some() {
            break;
        }
    }
    let (gp_s, gp_e, div_pos) = prog_found?;
    let gp_off = pe.rva_to_offset(gp_s, bytes.len())?;
    let gp_code = bytes.get(gp_off..gp_off + (gp_e - gp_s) as usize)?;

    // 5a. `state_off`: `cmp dword [rax|rcx + off], 1` followed shortly by `cmp dword [rax|rcx + off], 2`
    let mut state_off = None;
    for i in 0..div_pos.saturating_sub(3) {
        if gp_code[i] == 0x83
            && (gp_code[i + 1] == 0x78 || gp_code[i + 1] == 0x79)
            && gp_code[i + 3] == 0x01
        {
            let reg = gp_code[i + 1];
            let off = gp_code[i + 2];
            let win_end = (i + 36).min(div_pos.saturating_sub(3));
            for j in (i + 4)..win_end {
                if gp_code[j] == 0x83
                    && gp_code[j + 1] == reg
                    && gp_code[j + 2] == off
                    && gp_code[j + 3] == 0x02
                {
                    state_off = Some(off as u32);
                    break;
                }
            }
            if state_off.is_some() {
                break;
            }
        }
    }
    let state_off = state_off?;

    // 5b. `GetCurTimeMs` callee: last relative CALL within 40 bytes before `divsd [1000.0]`
    let mut get_cur_time_ms_rva = None;
    for i in div_pos.saturating_sub(40)..div_pos.saturating_sub(4) {
        if gp_code[i] == 0xE8 {
            if let Some(rel) = read_i32_le(gp_code, i + 1) {
                let tgt = gp_s.wrapping_add((i + 5) as u32).wrapping_add(rel as u32);
                if text.contains_rva(tgt) {
                    get_cur_time_ms_rva = Some(tgt);
                }
            }
        }
    }
    let get_cur_time_ms_rva = get_cur_time_ms_rva?;

    // 5c. `start_offset_off`: `subsd xmm0, [rax|rcx + disp]` right after `divsd [1000.0]`
    let mut start_offset_off = None;
    let sub_end = (div_pos + 48).min(gp_code.len());
    for i in div_pos..sub_end {
        if i + 8 <= gp_code.len()
            && gp_code[i] == 0xF2
            && gp_code[i + 1] == 0x0F
            && gp_code[i + 2] == 0x5C
            && (gp_code[i + 3] == 0x80 || gp_code[i + 3] == 0x81)
        {
            if let Some(d) = read_u32_le(gp_code, i + 4).filter(|&v| v < 0x1000) {
                start_offset_off = Some(d);
                break;
            }
        }
        if i + 5 <= gp_code.len()
            && gp_code[i] == 0xF2
            && gp_code[i + 1] == 0x0F
            && gp_code[i + 2] == 0x5C
            && (gp_code[i + 3] == 0x40 || gp_code[i + 3] == 0x41)
        {
            start_offset_off = Some(gp_code[i + 4] as u32);
            break;
        }
    }
    let start_offset_off = start_offset_off?;

    // 5d. `duration_off`: `comisd xmm0, [rcx|rax + disp]` within 160 bytes after `divsd [1000.0]`
    let mut duration_off = None;
    let cmp_end = (div_pos + 160).min(gp_code.len());
    for i in div_pos..cmp_end {
        if i + 8 <= gp_code.len()
            && gp_code[i] == 0x66
            && gp_code[i + 1] == 0x0F
            && gp_code[i + 2] == 0x2F
            && (gp_code[i + 3] == 0x81 || gp_code[i + 3] == 0x80)
        {
            if let Some(d) = read_u32_le(gp_code, i + 4).filter(|&v| v < 0x1000) {
                duration_off = Some(d);
                break;
            }
        }
        if i + 5 <= gp_code.len()
            && gp_code[i] == 0x66
            && gp_code[i + 1] == 0x0F
            && gp_code[i + 2] == 0x2F
            && (gp_code[i + 3] == 0x41 || gp_code[i + 3] == 0x40)
        {
            duration_off = Some(gp_code[i + 4] as u32);
            break;
        }
    }
    let duration_off = duration_off?;

    // 5e. Optional `media_last_pos_ms_off`: after `mulsd xmm0, [1000.0]`, 2nd CALL -> last CALL -> `add rax, disp32`
    let mut media_last_pos_ms_off = None;
    for i in div_pos..gp_code.len().saturating_sub(7) {
        if gp_code[i] == 0xF2
            && gp_code[i + 1] == 0x0F
            && gp_code[i + 2] == 0x59
            && gp_code[i + 3] == 0x05
        {
            let Some(disp) = read_i32_le(gp_code, i + 4) else {
                continue;
            };
            let const_rva = gp_s.wrapping_add((i + 8) as u32).wrapping_add(disp as u32);
            let is_1000 = pe
                .rva_to_offset(const_rva, bytes.len())
                .and_then(|o| read_f64_le(bytes, o))
                .is_some_and(|v| (v - 1000.0).abs() < 1e-6);
            if !is_1000 {
                continue;
            }
            let mut call_idx = 0usize;
            let scan_end = (i + 112).min(gp_code.len().saturating_sub(4));
            for j in (i + 8)..scan_end {
                if gp_code[j] == 0xE8 {
                    if let Some(rel) = read_i32_le(gp_code, j + 1) {
                        let tgt = gp_s.wrapping_add((j + 5) as u32).wrapping_add(rel as u32);
                        if text.contains_rva(tgt) {
                            call_idx += 1;
                            if call_idx == 2 {
                                if let Some((us, ue)) = pe.find_function_bounds(bytes, tgt) {
                                    let sub_calls =
                                        collect_text_rel_calls(&pe, bytes, &text, us, ue, false);
                                    if let Some(&(_, last_sub)) = sub_calls.last() {
                                        if let Some((ms, me)) =
                                            pe.find_function_bounds(bytes, last_sub)
                                        {
                                            if let Some(mo) = pe.rva_to_offset(ms, bytes.len()) {
                                                if let Some(mcode) =
                                                    bytes.get(mo..mo + (me - ms) as usize)
                                                {
                                                    for k in 0..mcode.len().saturating_sub(5) {
                                                        // `48 05 <disp32>` (`add rax, disp32`)
                                                        if mcode[k] == 0x48 && mcode[k + 1] == 0x05
                                                        {
                                                            if let Some(d) =
                                                                read_u32_le(mcode, k + 2)
                                                            {
                                                                if d > 0 && d < 0x1000 {
                                                                    media_last_pos_ms_off = Some(d);
                                                                    break;
                                                                }
                                                            }
                                                        }
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                                break;
                            }
                        }
                    }
                }
            }
            break;
        }
    }

    // 6. Parse `GetCurTimeMs` -> `stream_ptr_off`, `dev_glue_ptr_off`, `dev_clock_vt_off`, `media_seek_ms_off`
    let (ct_s, ct_e) = pe.find_function_bounds(bytes, get_cur_time_ms_rva)?;
    let ct_off = pe.rva_to_offset(ct_s, bytes.len())?;
    let ct_code = bytes.get(ct_off..ct_off + (ct_e - ct_s) as usize)?;
    let mut add_imms: Vec<u32> = Vec::new();
    let mut dev_clock_vt_off = None;
    for i in 0..ct_code.len() {
        if i + 4 <= ct_code.len()
            && ct_code[i] == 0x48
            && ct_code[i + 1] == 0x83
            && (ct_code[i + 2] == 0xC0 || ct_code[i + 2] == 0xC1)
        {
            let imm = ct_code[i + 3] as u32;
            if imm > 0 && !add_imms.contains(&imm) {
                add_imms.push(imm);
            }
        }
        if i + 6 <= ct_code.len() && ct_code[i] == 0xFF && ct_code[i + 1] == 0x90 {
            if let Some(d) = read_u32_le(ct_code, i + 2).filter(|&v| v < 0x1000 && (v & 7) == 0) {
                dev_clock_vt_off = Some(d);
            }
        }
    }
    let stream_ptr_off = *add_imms.first()?;
    let dev_glue_ptr_off = *add_imms.get(1)?;
    let dev_clock_vt_off = dev_clock_vt_off?;

    // Resolve `media_seek_ms_off` from the `AudioStream::GetCurPositionMs` callee inside `GetCurTimeMs`
    let ct_calls = collect_text_rel_calls(&pe, bytes, &text, ct_s, ct_e, false);
    let mut media_seek_ms_off = None;
    for (_, callee) in ct_calls {
        let Some((s2, e2)) = pe.find_function_bounds(bytes, callee) else {
            continue;
        };
        let len2 = e2.saturating_sub(s2);
        if !(60..=180).contains(&len2) {
            continue;
        }
        let sub_calls = collect_text_rel_calls(&pe, bytes, &text, s2, e2, false);
        if let Some(&(_, last_sub)) = sub_calls.last() {
            if let Some(off) = parse_small_getter_field_offset(&pe, bytes, last_sub) {
                media_seek_ms_off = Some(off);
                break;
            }
        }
    }
    let media_seek_ms_off = media_seek_ms_off?;

    // 7. Resolve `AudioDeviceGlue` concrete `dev_impl_ptr_off` and pre-resolve `DirectSound` / `Wasapi` clocks
    let dev_glue_vt_rva =
        pe.find_msvc64_rtti_vtable_rva(bytes, b".?AVAudioDeviceGlue@audio@@\0", va_base)?;
    let dev_glue_vt_off = pe.rva_to_offset(dev_glue_vt_rva, bytes.len())?;
    let glue_clock_va = read_u64_le(bytes, dev_glue_vt_off + dev_clock_vt_off as usize)?;
    let glue_clock_rva = u32::try_from(glue_clock_va.checked_sub(va_base)?).ok()?;
    let (gs, ge) = pe.find_function_bounds(bytes, glue_clock_rva)?;
    let g_off = pe.rva_to_offset(gs, bytes.len())?;
    let g_code = bytes.get(g_off..g_off + (ge - gs) as usize)?;
    // 1st `add rax, imm8` is mutex lock (`+0x20`), 2nd is `unique_ptr<IAudioDevice>` (`+0x08`)
    let mut dev_impl_ptr_off = None;
    let mut g_add_seen = 0usize;
    for i in 0..g_code.len().saturating_sub(3) {
        if g_code[i] == 0x48
            && g_code[i + 1] == 0x83
            && (g_code[i + 2] == 0xC0 || g_code[i + 2] == 0xC1)
        {
            g_add_seen += 1;
            if g_add_seen == 2 {
                dev_impl_ptr_off = Some(g_code[i + 3] as u32);
                break;
            }
        }
    }
    let dev_impl_ptr_off = dev_impl_ptr_off?;

    let mut device_clock_offsets = Vec::new();
    for backend_rtti in [
        b".?AVDirectSound@audio@@\0".as_slice(),
        b".?AVWasapi@audio@@\0".as_slice(),
    ] {
        if let Some(vt_rva) = pe.find_msvc64_rtti_vtable_rva(bytes, backend_rtti, va_base) {
            if let Some(vt_off) = pe.rva_to_offset(vt_rva, bytes.len()) {
                if let Some(fn_va) = read_u64_le(bytes, vt_off + dev_clock_vt_off as usize) {
                    if let Some(fn_rva) =
                        fn_va.checked_sub(va_base).and_then(|d| u32::try_from(d).ok())
                    {
                        if let Some(clock_off) =
                            parse_small_getter_field_offset(&pe, bytes, fn_rva)
                        {
                            device_clock_offsets.push((vt_rva, clock_off));
                        }
                    }
                }
            }
        }
    }

    if device_clock_offsets.is_empty() && media_last_pos_ms_off.is_none() {
        return None;
    }

    Some(NetEaseAudioClockLayout {
        singleton_rva,
        audio_player_vtable_rva: ap_vt_rva,
        state_off,
        start_offset_off,
        duration_off,
        stream_ptr_off,
        dev_glue_ptr_off,
        dev_impl_ptr_off,
        media_seek_ms_off,
        media_last_pos_ms_off,
        device_clock_offsets,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Build a minimal valid mapped PE32 image containing both a synthetic `CreateLyricHost`
    /// export chain and a synthetic 32-bit MSVC RTTI `CAudioDecodeForPCM` vtable chain.
    fn build_synthetic_mapped_pe32(live_base: u32) -> Vec<u8> {
        let mut img = vec![0u8; 0x4000];
        img[0..2].copy_from_slice(b"MZ");
        let pe_off = 0x80usize;
        img[0x3C..0x40].copy_from_slice(&(pe_off as u32).to_le_bytes());
        img[pe_off..pe_off + 4].copy_from_slice(b"PE\0\0");
        img[pe_off + 4..pe_off + 6].copy_from_slice(&0x014Cu16.to_le_bytes()); // x86
        img[pe_off + 6..pe_off + 8].copy_from_slice(&1u16.to_le_bytes()); // 1 section
        img[pe_off + 20..pe_off + 22].copy_from_slice(&0xE0u16.to_le_bytes()); // opt size

        let opt_off = pe_off + 24;
        img[opt_off..opt_off + 2].copy_from_slice(&0x010Bu16.to_le_bytes()); // PE32
        let img_len = img.len() as u32;
        img[opt_off + 28..opt_off + 32].copy_from_slice(&live_base.to_le_bytes());
        img[opt_off + 56..opt_off + 60].copy_from_slice(&img_len.to_le_bytes());
        // Export dir at RVA 0x2000
        img[opt_off + 96..opt_off + 100].copy_from_slice(&0x2000u32.to_le_bytes());
        img[opt_off + 100..opt_off + 104].copy_from_slice(&0x100u32.to_le_bytes());

        // Export directory at 0x2000
        let eo = 0x2000usize;
        img[eo + 20..eo + 24].copy_from_slice(&1u32.to_le_bytes()); // n_funcs
        img[eo + 24..eo + 28].copy_from_slice(&1u32.to_le_bytes()); // n_names
        img[eo + 28..eo + 32].copy_from_slice(&0x2040u32.to_le_bytes()); // funcs table
        img[eo + 32..eo + 36].copy_from_slice(&0x2050u32.to_le_bytes()); // names table
        img[eo + 36..eo + 40].copy_from_slice(&0x2060u32.to_le_bytes()); // ords table
        img[0x2040..0x2044].copy_from_slice(&0x1200u32.to_le_bytes()); // CreateLyricHost RVA
        img[0x2050..0x2054].copy_from_slice(&0x2070u32.to_le_bytes()); // name RVA
        img[0x2060..0x2062].copy_from_slice(&0u16.to_le_bytes()); // ordinal 0
        img[0x2070..0x2070 + 16].copy_from_slice(b"CreateLyricHost\0");

        // CreateLyricHost @ 0x1200 -> CALL 0x1040 (rel = 0x1040 - (0x1200 + 8 + 5) = -0x1CD)
        let call_pos = 0x1208usize;
        img[call_pos] = 0xE8;
        let rel = (0x1040i32) - ((call_pos + 5) as i32);
        img[call_pos + 1..call_pos + 5].copy_from_slice(&rel.to_le_bytes());

        // Constructor @ 0x1040 -> `C7 07 <expected_vtable_va>`
        let expected_lyric_vt = live_base + 0x2800;
        img[0x104C] = 0xC7;
        img[0x104D] = 0x07;
        img[0x104E..0x1052].copy_from_slice(&expected_lyric_vt.to_le_bytes());

        // RTTI TypeDescriptor @ 0x3000 (`name` at 0x3008)
        let td_va = live_base + 0x3000;
        let name = b".?AVCAudioDecodeForPCM@@\0";
        img[0x3008..0x3008 + name.len()].copy_from_slice(name);

        // RTTICompleteObjectLocator @ 0x3100
        let col_va = live_base + 0x3100;
        img[0x3100..0x3104].copy_from_slice(&0u32.to_le_bytes()); // sig=0
        img[0x3104..0x3108].copy_from_slice(&0u32.to_le_bytes()); // offset=0
        img[0x3108..0x310C].copy_from_slice(&0u32.to_le_bytes()); // cdOffset=0
        img[0x310C..0x3110].copy_from_slice(&td_va.to_le_bytes());
        img[0x3110..0x3114].copy_from_slice(&(live_base + 0x3200).to_le_bytes());

        // Vtable meta-slot @ 0x3300 pointing to col_va -> vtable @ 0x3304 (with valid vtable[0] code ptr)
        img[0x3300..0x3304].copy_from_slice(&col_va.to_le_bytes());
        img[0x3304..0x3308].copy_from_slice(&(live_base + 0x1000).to_le_bytes());

        img
    }

    #[test]
    fn resolves_wesing_lyric_host_export_and_msvc32_rtti_vtable() {
        let base = 0x6A20_0000u32; // Simulated ASLR-relocated module base
        let img = build_synthetic_mapped_pe32(base);

        let lyric_vt = resolve_wesing_lyric_host_vtable_va(&img, base, true);
        assert_eq!(lyric_vt, Some(base + 0x2800));

        let pcm_vt = find_msvc32_rtti_vtable_va(&img, base, true, b".?AVCAudioDecodeForPCM@@\0");
        assert_eq!(pcm_vt, Some(base + 0x3304));

        // Missing RTTI class returns None cleanly
        assert_eq!(
            find_msvc32_rtti_vtable_va(&img, base, true, b".?AVDoesNotExist@@\0"),
            None
        );
    }

    /// Build a minimal valid raw on-disk PE64 image mimicking NetEase `cloudmusic.dll`'s
    /// `MAudioPlayer` -> `AudioPlayer::GetInstance` -> `GetProgress` -> `GetCurTimeMs` -> `DirectSound`/`Wasapi`
    /// RTTI + `.pdata` + machine code layout so our zero-hardcoded resolver is unit-tested on Linux & Windows CI.
    fn build_synthetic_netease_pe64() -> Vec<u8> {
        // Layout (file offsets == RVAs for simplicity with 4 aligned sections):
        // .text  @ 0x1000 (size 0x2000)
        // .rdata @ 0x3000 (size 0x2000)
        // .data  @ 0x5000 (size 0x2000)
        // .pdata @ 0x7000 (size 0x1000)
        let img_base: u64 = 0x0000_0001_8000_0000;
        let mut img = vec![0u8; 0x8000];
        img[0..2].copy_from_slice(b"MZ");
        let pe_off = 0x80usize;
        img[0x3C..0x40].copy_from_slice(&(pe_off as u32).to_le_bytes());
        img[pe_off..pe_off + 4].copy_from_slice(b"PE\0\0");
        img[pe_off + 4..pe_off + 6].copy_from_slice(&0x8664u16.to_le_bytes()); // AMD64
        img[pe_off + 6..pe_off + 8].copy_from_slice(&4u16.to_le_bytes()); // 4 sections
        img[pe_off + 20..pe_off + 22].copy_from_slice(&0xF0u16.to_le_bytes()); // opt size

        let opt_off = pe_off + 24;
        img[opt_off..opt_off + 2].copy_from_slice(&0x020Bu16.to_le_bytes()); // PE32+
        img[opt_off + 24..opt_off + 32].copy_from_slice(&img_base.to_le_bytes());
        let img_len = img.len() as u32;
        img[opt_off + 56..opt_off + 60].copy_from_slice(&img_len.to_le_bytes());

        let sec_off = opt_off + 0xF0;
        let sections: [(&[u8], u32, u32); 4] = [
            (b".text", 0x1000, 0x2000),
            (b".rdata", 0x3000, 0x2000),
            (b".data", 0x5000, 0x2000),
            (b".pdata", 0x7000, 0x1000),
        ];
        for (idx, (name, va, sz)) in sections.iter().enumerate() {
            let o = sec_off + idx * 40;
            img[o..o + name.len()].copy_from_slice(name);
            img[o + 8..o + 12].copy_from_slice(&sz.to_le_bytes());
            img[o + 12..o + 16].copy_from_slice(&va.to_le_bytes());
            img[o + 16..o + 20].copy_from_slice(&sz.to_le_bytes());
            img[o + 20..o + 24].copy_from_slice(&va.to_le_bytes());
        }

        let mut pdata_entries: Vec<(u32, u32)> = Vec::new();
        let write_call = |buf: &mut [u8], at: u32, target: u32| {
            buf[at as usize] = 0xE8;
            let rel = (target as i32) - ((at + 5) as i32);
            buf[(at + 1) as usize..(at + 5) as usize].copy_from_slice(&rel.to_le_bytes());
        };

        // Helper to emit a 64-bit MSVC RTTI TypeDescriptor (.data) + COL (.rdata) + vtable (.rdata)
        let emit_rtti_vtable = |buf: &mut [u8],
                                name: &[u8],
                                td_rva: u32,
                                col_rva: u32,
                                vt_rva: u32,
                                slots: &[(usize, u32)]| {
            buf[(td_rva + 0x10) as usize..(td_rva + 0x10) as usize + name.len()]
                .copy_from_slice(name);
            buf[col_rva as usize..col_rva as usize + 4].copy_from_slice(&1u32.to_le_bytes()); // sig=1
            buf[(col_rva + 12) as usize..(col_rva + 16) as usize]
                .copy_from_slice(&td_rva.to_le_bytes());
            let col_va = img_base + col_rva as u64;
            buf[(vt_rva - 8) as usize..vt_rva as usize].copy_from_slice(&col_va.to_le_bytes());
            for &(slot_idx, fn_rva) in slots {
                let fn_va = img_base + fn_rva as u64;
                let off = vt_rva as usize + slot_idx * 8;
                buf[off..off + 8].copy_from_slice(&fn_va.to_le_bytes());
            }
        };

        // Constants in .rdata: 1000.0 @ 0x3000
        img[0x3000..0x3008].copy_from_slice(&1000.0f64.to_le_bytes());

        // Functions in .text:
        // 0x1100..0x1130: AudioPlayer::GetInstance() -> LEA rax, [singleton @ 0x5800]
        pdata_entries.push((0x1100, 0x1130));
        img[0x1110..0x1113].copy_from_slice(&[0x48, 0x8D, 0x05]);
        let disp_singleton = (0x5800i32) - (0x1117i32);
        img[0x1113..0x1117].copy_from_slice(&disp_singleton.to_le_bytes());

        // 0x1200..0x1230: MAudioPlayer slot0 -> calls GetInstance, dummy
        pdata_entries.push((0x1200, 0x1230));
        write_call(&mut img, 0x1208, 0x1100);
        write_call(&mut img, 0x1212, 0x1280);
        pdata_entries.push((0x1280, 0x12A0));

        // 0x1240..0x1270: MAudioPlayer slot1 -> calls GetInstance, GetProgress (0x1400)
        pdata_entries.push((0x1240, 0x1270));
        write_call(&mut img, 0x1248, 0x1100);
        write_call(&mut img, 0x1252, 0x1400);

        // 0x1400..0x1540: AudioPlayer::GetProgress()
        pdata_entries.push((0x1400, 0x1540));
        // state_off = 0x60: cmp [rax+0x60], 1; cmp [rax+0x60], 2
        img[0x1410..0x1414].copy_from_slice(&[0x83, 0x78, 0x60, 0x01]);
        img[0x1418..0x141C].copy_from_slice(&[0x83, 0x78, 0x60, 0x02]);
        // CALL GetCurTimeMs (0x1600) right before divsd [1000.0]
        write_call(&mut img, 0x1430, 0x1600);
        // divsd xmm0, [0x3000] @ 0x1440
        img[0x1440..0x1444].copy_from_slice(&[0xF2, 0x0F, 0x5E, 0x05]);
        let disp_1000_div = (0x3000i32) - (0x1448i32);
        img[0x1444..0x1448].copy_from_slice(&disp_1000_div.to_le_bytes());
        // subsd xmm0, [rax + 0x98] @ 0x144C
        img[0x144C..0x1450].copy_from_slice(&[0xF2, 0x0F, 0x5C, 0x80]);
        img[0x1450..0x1454].copy_from_slice(&0x98u32.to_le_bytes());
        // comisd xmm0, [rcx + 0xA8] @ 0x1460
        img[0x1460..0x1464].copy_from_slice(&[0x66, 0x0F, 0x2F, 0x81]);
        img[0x1464..0x1468].copy_from_slice(&0xA8u32.to_le_bytes());
        // mulsd xmm0, [0x3000] @ 0x14A0 followed by 2 calls (2nd = UpdateProg @ 0x1800)
        img[0x14A0..0x14A4].copy_from_slice(&[0xF2, 0x0F, 0x59, 0x05]);
        let disp_1000_mul = (0x3000i32) - (0x14A8i32);
        img[0x14A4..0x14A8].copy_from_slice(&disp_1000_mul.to_le_bytes());
        write_call(&mut img, 0x14B0, 0x1280);
        write_call(&mut img, 0x14BE, 0x1800);

        // 0x1600..0x16B0: GetCurTimeMs()
        pdata_entries.push((0x1600, 0x16B0));
        img[0x1610..0x1614].copy_from_slice(&[0x48, 0x83, 0xC0, 0x28]); // stream_ptr_off = 0x28
        write_call(&mut img, 0x1620, 0x1700); // AudioStream::GetCurPositionMs
        img[0x1630..0x1634].copy_from_slice(&[0x48, 0x83, 0xC0, 0x30]); // dev_glue_ptr_off = 0x30
        img[0x1640..0x1642].copy_from_slice(&[0xFF, 0x90]); // call [rax + 0x90]
        img[0x1642..0x1646].copy_from_slice(&0x90u32.to_le_bytes());

        // 0x1700..0x1760 (len 96): AudioStream::GetCurPositionMs -> calls Media::GetCurPosMs (0x1780)
        pdata_entries.push((0x1700, 0x1760));
        write_call(&mut img, 0x1748, 0x1780);

        // 0x1780..0x17B0 (len 48): AudioStreamMedia::GetCurPosMs -> mov rax, [rax + 0x48]
        pdata_entries.push((0x1780, 0x17B0));
        img[0x1798..0x179C].copy_from_slice(&[0x48, 0x8B, 0x40, 0x48]);

        // 0x1800..0x1860: UpdateProg -> calls Media::SetLastPosMs (0x1880)
        pdata_entries.push((0x1800, 0x1860));
        write_call(&mut img, 0x1848, 0x1880);

        // 0x1880..0x18D0: Media::SetLastPosMs -> add rax, 0x150
        pdata_entries.push((0x1880, 0x18D0));
        img[0x18A0..0x18A2].copy_from_slice(&[0x48, 0x05]);
        img[0x18A2..0x18A6].copy_from_slice(&0x150u32.to_le_bytes());

        // 0x1900..0x1960: AudioDeviceGlue::GetClockUs -> 1st add +0x20 (lock), 2nd add +0x08 (dev_impl)
        pdata_entries.push((0x1900, 0x1960));
        img[0x1910..0x1914].copy_from_slice(&[0x48, 0x83, 0xC0, 0x20]);
        img[0x1924..0x1928].copy_from_slice(&[0x48, 0x83, 0xC0, 0x08]);

        // 0x1980..0x19B0: DirectSound::GetClockUs -> mov rax, [rax + 0x168]
        pdata_entries.push((0x1980, 0x19B0));
        img[0x1990..0x1993].copy_from_slice(&[0x48, 0x8B, 0x80]);
        img[0x1993..0x1997].copy_from_slice(&0x168u32.to_le_bytes());

        // 0x19C0..0x1A00: Wasapi::GetClockUs -> mov rax, [rax + 0x1B8]
        pdata_entries.push((0x19C0, 0x1A00));
        img[0x19E0..0x19E3].copy_from_slice(&[0x48, 0x8B, 0x80]);
        img[0x19E3..0x19E7].copy_from_slice(&0x1B8u32.to_le_bytes());

        // Emit sorted .pdata table @ 0x7000
        pdata_entries.sort_by_key(|&(b, _)| b);
        for (i, &(b, e)) in pdata_entries.iter().enumerate() {
            let o = 0x7000 + i * 12;
            img[o..o + 4].copy_from_slice(&b.to_le_bytes());
            img[o + 4..o + 8].copy_from_slice(&e.to_le_bytes());
        }

        // Emit RTTI vtables
        emit_rtti_vtable(
            &mut img,
            b".?AVMAudioPlayer@player@@\0",
            0x5000,
            0x3100,
            0x3208,
            &[(0, 0x1200), (1, 0x1240)],
        );
        emit_rtti_vtable(
            &mut img,
            b".?AVAudioPlayer@audio@@\0",
            0x5080,
            0x3140,
            0x3308,
            &[(0, 0x1280)],
        );
        emit_rtti_vtable(
            &mut img,
            b".?AVAudioDeviceGlue@audio@@\0",
            0x5100,
            0x3180,
            0x3408,
            &[(0, 0x1280), (0x90 / 8, 0x1900)],
        );
        emit_rtti_vtable(
            &mut img,
            b".?AVDirectSound@audio@@\0",
            0x5180,
            0x31C0,
            0x3608,
            &[(0, 0x1280), (0x90 / 8, 0x1980)],
        );
        emit_rtti_vtable(
            &mut img,
            b".?AVWasapi@audio@@\0",
            0x5200,
            0x3200 - 0x20,
            0x3808,
            &[(0, 0x1280), (0x90 / 8, 0x19C0)],
        );

        img
    }

    #[test]
    fn resolves_synthetic_netease_pe64_audio_clock_layout() {
        let pe_bytes = build_synthetic_netease_pe64();
        let layout = resolve_netease_audio_clock_layout(&pe_bytes, false, None)
            .expect("synthetic NetEase PE64 should resolve cleanly");
        assert_eq!(layout.singleton_rva, 0x5800);
        assert_eq!(layout.audio_player_vtable_rva, 0x3308);
        assert_eq!(layout.state_off, 0x60);
        assert_eq!(layout.start_offset_off, 0x98);
        assert_eq!(layout.duration_off, 0xA8);
        assert_eq!(layout.stream_ptr_off, 0x28);
        assert_eq!(layout.dev_glue_ptr_off, 0x30);
        assert_eq!(layout.dev_impl_ptr_off, 0x08);
        assert_eq!(layout.media_seek_ms_off, 0x48);
        assert_eq!(layout.media_last_pos_ms_off, Some(0x150));
        assert_eq!(
            layout.device_clock_offsets,
            vec![(0x3608, 0x168), (0x3808, 0x1B8)]
        );
    }
}

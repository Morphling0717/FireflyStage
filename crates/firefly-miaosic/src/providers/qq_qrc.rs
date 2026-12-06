//! Pure-Rust QQ Music QRC encrypted lyrics decryptor (custom 3DES + Zlib) and karaoke-to-LRC parser.
//! Algorithm faithfully matches QQ Music QRC specification / `goqrcdec`.

use crate::error::{MiaosicError, Result};
use crate::lyric::{FuriganaSegment, LyricLine, LyricWord};
use flate2::read::ZlibDecoder;
use regex::Regex;
use std::io::Read;
use std::sync::OnceLock;

const QRC_KEY: &[u8] = b"!@#)(*$%123ZXC!@!@#)(NHL";

const SBOX1: [u32; 64] = [
    14, 4, 13, 1, 2, 15, 11, 8, 3, 10, 6, 12, 5, 9, 0, 7, 0, 15, 7, 4, 14, 2, 13, 1, 10, 6, 12, 11,
    9, 5, 3, 8, 4, 1, 14, 8, 13, 6, 2, 11, 15, 12, 9, 7, 3, 10, 5, 0, 15, 12, 8, 2, 4, 9, 1, 7, 5,
    11, 3, 14, 10, 0, 6, 13,
];
const SBOX2: [u32; 64] = [
    15, 1, 8, 14, 6, 11, 3, 4, 9, 7, 2, 13, 12, 0, 5, 10, 3, 13, 4, 7, 15, 2, 8, 15, 12, 0, 1, 10,
    6, 9, 11, 5, 0, 14, 7, 11, 10, 4, 13, 1, 5, 8, 12, 6, 9, 3, 2, 15, 13, 8, 10, 1, 3, 15, 4, 2,
    11, 6, 7, 12, 0, 5, 14, 9,
];
const SBOX3: [u32; 64] = [
    10, 0, 9, 14, 6, 3, 15, 5, 1, 13, 12, 7, 11, 4, 2, 8, 13, 7, 0, 9, 3, 4, 6, 10, 2, 8, 5, 14, 12,
    11, 15, 1, 13, 6, 4, 9, 8, 15, 3, 0, 11, 1, 2, 12, 5, 10, 14, 7, 1, 10, 13, 0, 6, 9, 8, 7, 4,
    15, 14, 3, 11, 5, 2, 12,
];
const SBOX4: [u32; 64] = [
    7, 13, 14, 3, 0, 6, 9, 10, 1, 2, 8, 5, 11, 12, 4, 15, 13, 8, 11, 5, 6, 15, 0, 3, 4, 7, 2, 12,
    1, 10, 14, 9, 10, 6, 9, 0, 12, 11, 7, 13, 15, 1, 3, 14, 5, 2, 8, 4, 3, 15, 0, 6, 10, 10, 13, 8,
    9, 4, 5, 11, 12, 7, 2, 14,
];
const SBOX5: [u32; 64] = [
    2, 12, 4, 1, 7, 10, 11, 6, 8, 5, 3, 15, 13, 0, 14, 9, 14, 11, 2, 12, 4, 7, 13, 1, 5, 0, 15, 10,
    3, 9, 8, 6, 4, 2, 1, 11, 10, 13, 7, 8, 15, 9, 12, 5, 6, 3, 0, 14, 11, 8, 12, 7, 1, 14, 2, 13,
    6, 15, 0, 9, 10, 4, 5, 3,
];
const SBOX6: [u32; 64] = [
    12, 1, 10, 15, 9, 2, 6, 8, 0, 13, 3, 4, 14, 7, 5, 11, 10, 15, 4, 2, 7, 12, 9, 5, 6, 1, 13, 14,
    0, 11, 3, 8, 9, 14, 15, 5, 2, 8, 12, 3, 7, 0, 4, 10, 1, 13, 11, 6, 4, 3, 2, 12, 9, 5, 15, 10,
    11, 14, 1, 7, 6, 0, 8, 13,
];
const SBOX7: [u32; 64] = [
    4, 11, 2, 14, 15, 0, 8, 13, 3, 12, 9, 7, 5, 10, 6, 1, 13, 0, 11, 7, 4, 9, 1, 10, 14, 3, 5, 12,
    2, 15, 8, 6, 1, 4, 11, 13, 12, 3, 7, 14, 10, 15, 6, 8, 0, 5, 9, 2, 6, 11, 13, 8, 1, 4, 10, 7,
    9, 5, 0, 15, 14, 2, 3, 12,
];
const SBOX8: [u32; 64] = [
    13, 2, 8, 4, 6, 15, 11, 1, 10, 9, 3, 14, 5, 0, 12, 7, 1, 15, 13, 8, 10, 3, 7, 4, 12, 5, 6, 11,
    0, 14, 9, 2, 7, 11, 4, 1, 9, 12, 14, 2, 0, 6, 10, 13, 15, 3, 5, 8, 2, 1, 14, 7, 4, 10, 8, 13,
    15, 12, 9, 0, 3, 5, 6, 11,
];

#[inline]
fn bit_num_key_byte(a: &[u8; 8], b: usize, c: u32) -> u32 {
    let i = (b / 32) * 4 + 3 - (b % 32) / 8;
    (((a[i] as u32) >> (7 - (b % 8))) & 0x01) << c
}

#[inline]
fn bit_num_key(a: &[u32], b: usize, c: u32) -> u32 {
    let i = (b / 32) * 4 + 3 - (b % 32) / 8;
    ((a[i] >> (7 - (b % 8))) & 0x01) << c
}

#[inline]
fn bit_num_intr(a: u32, b: usize, c: u32) -> u32 {
    ((a >> (31 - b)) & 0x01) << c
}

#[inline]
fn bit_num_intl(a: u32, b: u32, c: u32) -> u32 {
    (a.wrapping_shl(b) & 0x8000_0000) >> c
}

#[inline]
fn sbox_bit(a: u8) -> usize {
    ((a & 0x20) | ((a & 0x1f) >> 1) | ((a & 0x01) << 4)) as usize
}

fn des_key_setup(key: &[u32], schedule: &mut [[u8; 6]; 16], decrypt: bool) {
    const KEY_RND_SHIFT: [u32; 16] = [1, 1, 2, 2, 2, 2, 2, 2, 1, 2, 2, 2, 2, 2, 2, 1];
    const KEY_PERM_C: [usize; 28] = [
        56, 48, 40, 32, 24, 16, 8, 0, 57, 49, 41, 33, 25, 17, 9, 1, 58, 50, 42, 34, 26, 18, 10, 2,
        59, 51, 43, 35,
    ];
    const KEY_PERM_D: [usize; 28] = [
        62, 54, 46, 38, 30, 22, 14, 6, 61, 53, 45, 37, 29, 21, 13, 5, 60, 52, 44, 36, 28, 20, 12,
        4, 27, 19, 11, 3,
    ];
    const KEY_COMPRESSION: [usize; 48] = [
        13, 16, 10, 23, 0, 4, 2, 27, 14, 5, 20, 9, 22, 18, 11, 3, 25, 7, 15, 6, 26, 19, 12, 1, 40,
        51, 30, 36, 46, 54, 29, 39, 50, 44, 32, 47, 43, 48, 38, 55, 33, 52, 45, 41, 49, 35, 28, 31,
    ];

    let mut c: u32 = 0;
    let mut d: u32 = 0;
    for (i, &v) in KEY_PERM_C.iter().enumerate() {
        c |= bit_num_key(key, v, (31 - i) as u32);
    }
    for (i, &v) in KEY_PERM_D.iter().enumerate() {
        d |= bit_num_key(key, v, (31 - i) as u32);
    }

    for (i, &shift) in KEY_RND_SHIFT.iter().enumerate() {
        c = ((c << shift) | (c >> (28 - shift))) & 0xffff_fff0;
        d = ((d << shift) | (d >> (28 - shift))) & 0xffff_fff0;

        let subkey_idx = if decrypt { 15 - i } else { i };
        schedule[subkey_idx] = [0u8; 6];
        for j in 0..24 {
            schedule[subkey_idx][j / 8] |=
                bit_num_intr(c, KEY_COMPRESSION[j], (7 - (j % 8)) as u32) as u8;
        }
        for j in 24..48 {
            schedule[subkey_idx][j / 8] |=
                bit_num_intr(d, KEY_COMPRESSION[j] - 27, (7 - (j % 8)) as u32) as u8;
        }
    }
}

fn ip(input: &[u8; 8]) -> [u32; 2] {
    let s0 = bit_num_key_byte(input, 57, 31)
        | bit_num_key_byte(input, 49, 30)
        | bit_num_key_byte(input, 41, 29)
        | bit_num_key_byte(input, 33, 28)
        | bit_num_key_byte(input, 25, 27)
        | bit_num_key_byte(input, 17, 26)
        | bit_num_key_byte(input, 9, 25)
        | bit_num_key_byte(input, 1, 24)
        | bit_num_key_byte(input, 59, 23)
        | bit_num_key_byte(input, 51, 22)
        | bit_num_key_byte(input, 43, 21)
        | bit_num_key_byte(input, 35, 20)
        | bit_num_key_byte(input, 27, 19)
        | bit_num_key_byte(input, 19, 18)
        | bit_num_key_byte(input, 11, 17)
        | bit_num_key_byte(input, 3, 16)
        | bit_num_key_byte(input, 61, 15)
        | bit_num_key_byte(input, 53, 14)
        | bit_num_key_byte(input, 45, 13)
        | bit_num_key_byte(input, 37, 12)
        | bit_num_key_byte(input, 29, 11)
        | bit_num_key_byte(input, 21, 10)
        | bit_num_key_byte(input, 13, 9)
        | bit_num_key_byte(input, 5, 8)
        | bit_num_key_byte(input, 63, 7)
        | bit_num_key_byte(input, 55, 6)
        | bit_num_key_byte(input, 47, 5)
        | bit_num_key_byte(input, 39, 4)
        | bit_num_key_byte(input, 31, 3)
        | bit_num_key_byte(input, 23, 2)
        | bit_num_key_byte(input, 15, 1)
        | bit_num_key_byte(input, 7, 0);

    let s1 = bit_num_key_byte(input, 56, 31)
        | bit_num_key_byte(input, 48, 30)
        | bit_num_key_byte(input, 40, 29)
        | bit_num_key_byte(input, 32, 28)
        | bit_num_key_byte(input, 24, 27)
        | bit_num_key_byte(input, 16, 26)
        | bit_num_key_byte(input, 8, 25)
        | bit_num_key_byte(input, 0, 24)
        | bit_num_key_byte(input, 58, 23)
        | bit_num_key_byte(input, 50, 22)
        | bit_num_key_byte(input, 42, 21)
        | bit_num_key_byte(input, 34, 20)
        | bit_num_key_byte(input, 26, 19)
        | bit_num_key_byte(input, 18, 18)
        | bit_num_key_byte(input, 10, 17)
        | bit_num_key_byte(input, 2, 16)
        | bit_num_key_byte(input, 60, 15)
        | bit_num_key_byte(input, 52, 14)
        | bit_num_key_byte(input, 44, 13)
        | bit_num_key_byte(input, 36, 12)
        | bit_num_key_byte(input, 28, 11)
        | bit_num_key_byte(input, 20, 10)
        | bit_num_key_byte(input, 12, 9)
        | bit_num_key_byte(input, 4, 8)
        | bit_num_key_byte(input, 62, 7)
        | bit_num_key_byte(input, 54, 6)
        | bit_num_key_byte(input, 46, 5)
        | bit_num_key_byte(input, 38, 4)
        | bit_num_key_byte(input, 30, 3)
        | bit_num_key_byte(input, 22, 2)
        | bit_num_key_byte(input, 14, 1)
        | bit_num_key_byte(input, 6, 0);

    [s0, s1]
}

fn inv_ip(state: &[u32; 2]) -> [u8; 8] {
    let mut data = [0u8; 8];
    data[3] = (bit_num_intr(state[1], 7, 7)
        | bit_num_intr(state[0], 7, 6)
        | bit_num_intr(state[1], 15, 5)
        | bit_num_intr(state[0], 15, 4)
        | bit_num_intr(state[1], 23, 3)
        | bit_num_intr(state[0], 23, 2)
        | bit_num_intr(state[1], 31, 1)
        | bit_num_intr(state[0], 31, 0)) as u8;
    data[2] = (bit_num_intr(state[1], 6, 7)
        | bit_num_intr(state[0], 6, 6)
        | bit_num_intr(state[1], 14, 5)
        | bit_num_intr(state[0], 14, 4)
        | bit_num_intr(state[1], 22, 3)
        | bit_num_intr(state[0], 22, 2)
        | bit_num_intr(state[1], 30, 1)
        | bit_num_intr(state[0], 30, 0)) as u8;
    data[1] = (bit_num_intr(state[1], 5, 7)
        | bit_num_intr(state[0], 5, 6)
        | bit_num_intr(state[1], 13, 5)
        | bit_num_intr(state[0], 13, 4)
        | bit_num_intr(state[1], 21, 3)
        | bit_num_intr(state[0], 21, 2)
        | bit_num_intr(state[1], 29, 1)
        | bit_num_intr(state[0], 29, 0)) as u8;
    data[0] = (bit_num_intr(state[1], 4, 7)
        | bit_num_intr(state[0], 4, 6)
        | bit_num_intr(state[1], 12, 5)
        | bit_num_intr(state[0], 12, 4)
        | bit_num_intr(state[1], 20, 3)
        | bit_num_intr(state[0], 20, 2)
        | bit_num_intr(state[1], 28, 1)
        | bit_num_intr(state[0], 28, 0)) as u8;
    data[7] = (bit_num_intr(state[1], 3, 7)
        | bit_num_intr(state[0], 3, 6)
        | bit_num_intr(state[1], 11, 5)
        | bit_num_intr(state[0], 11, 4)
        | bit_num_intr(state[1], 19, 3)
        | bit_num_intr(state[0], 19, 2)
        | bit_num_intr(state[1], 27, 1)
        | bit_num_intr(state[0], 27, 0)) as u8;
    data[6] = (bit_num_intr(state[1], 2, 7)
        | bit_num_intr(state[0], 2, 6)
        | bit_num_intr(state[1], 10, 5)
        | bit_num_intr(state[0], 10, 4)
        | bit_num_intr(state[1], 18, 3)
        | bit_num_intr(state[0], 18, 2)
        | bit_num_intr(state[1], 26, 1)
        | bit_num_intr(state[0], 26, 0)) as u8;
    data[5] = (bit_num_intr(state[1], 1, 7)
        | bit_num_intr(state[0], 1, 6)
        | bit_num_intr(state[1], 9, 5)
        | bit_num_intr(state[0], 9, 4)
        | bit_num_intr(state[1], 17, 3)
        | bit_num_intr(state[0], 17, 2)
        | bit_num_intr(state[1], 25, 1)
        | bit_num_intr(state[0], 25, 0)) as u8;
    data[4] = (bit_num_intr(state[1], 0, 7)
        | bit_num_intr(state[0], 0, 6)
        | bit_num_intr(state[1], 8, 5)
        | bit_num_intr(state[0], 8, 4)
        | bit_num_intr(state[1], 16, 3)
        | bit_num_intr(state[0], 16, 2)
        | bit_num_intr(state[1], 24, 1)
        | bit_num_intr(state[0], 24, 0)) as u8;
    data
}

fn f_func(state: u32, key: &[u8; 6]) -> u32 {
    let t1 = bit_num_intl(state, 31, 0)
        | ((state & 0xf000_0000) >> 1)
        | bit_num_intl(state, 4, 5)
        | bit_num_intl(state, 3, 6)
        | ((state & 0x0f00_0000) >> 3)
        | bit_num_intl(state, 8, 11)
        | bit_num_intl(state, 7, 12)
        | ((state & 0x00f0_0000) >> 5)
        | bit_num_intl(state, 12, 17)
        | bit_num_intl(state, 11, 18)
        | ((state & 0x000f_0000) >> 7)
        | bit_num_intl(state, 16, 23);

    let t2 = bit_num_intl(state, 15, 0)
        | ((state & 0x0000_f000) << 15)
        | bit_num_intl(state, 20, 5)
        | bit_num_intl(state, 19, 6)
        | ((state & 0x0000_0f00) << 13)
        | bit_num_intl(state, 24, 11)
        | bit_num_intl(state, 23, 12)
        | ((state & 0x0000_00f0) << 11)
        | bit_num_intl(state, 28, 17)
        | bit_num_intl(state, 27, 18)
        | ((state & 0x0000_000f) << 9)
        | bit_num_intl(state, 0, 23);

    let mut lrg = [
        ((t1 >> 24) & 0xff) as u8,
        ((t1 >> 16) & 0xff) as u8,
        ((t1 >> 8) & 0xff) as u8,
        ((t2 >> 24) & 0xff) as u8,
        ((t2 >> 16) & 0xff) as u8,
        ((t2 >> 8) & 0xff) as u8,
    ];
    for i in 0..6 {
        lrg[i] ^= key[i];
    }

    let out = (SBOX1[sbox_bit(lrg[0] >> 2)] << 28)
        | (SBOX2[sbox_bit(((lrg[0] & 0x03) << 4) | (lrg[1] >> 4))] << 24)
        | (SBOX3[sbox_bit(((lrg[1] & 0x0f) << 2) | (lrg[2] >> 6))] << 20)
        | (SBOX4[sbox_bit(lrg[2] & 0x3f)] << 16)
        | (SBOX5[sbox_bit(lrg[3] >> 2)] << 12)
        | (SBOX6[sbox_bit(((lrg[3] & 0x03) << 4) | (lrg[4] >> 4))] << 8)
        | (SBOX7[sbox_bit(((lrg[4] & 0x0f) << 2) | (lrg[5] >> 6))] << 4)
        | SBOX8[sbox_bit(lrg[5] & 0x3f)];

    bit_num_intl(out, 15, 0)
        | bit_num_intl(out, 6, 1)
        | bit_num_intl(out, 19, 2)
        | bit_num_intl(out, 20, 3)
        | bit_num_intl(out, 28, 4)
        | bit_num_intl(out, 11, 5)
        | bit_num_intl(out, 27, 6)
        | bit_num_intl(out, 16, 7)
        | bit_num_intl(out, 0, 8)
        | bit_num_intl(out, 14, 9)
        | bit_num_intl(out, 22, 10)
        | bit_num_intl(out, 25, 11)
        | bit_num_intl(out, 4, 12)
        | bit_num_intl(out, 17, 13)
        | bit_num_intl(out, 30, 14)
        | bit_num_intl(out, 9, 15)
        | bit_num_intl(out, 1, 16)
        | bit_num_intl(out, 7, 17)
        | bit_num_intl(out, 23, 18)
        | bit_num_intl(out, 13, 19)
        | bit_num_intl(out, 31, 20)
        | bit_num_intl(out, 26, 21)
        | bit_num_intl(out, 2, 22)
        | bit_num_intl(out, 8, 23)
        | bit_num_intl(out, 18, 24)
        | bit_num_intl(out, 12, 25)
        | bit_num_intl(out, 29, 26)
        | bit_num_intl(out, 5, 27)
        | bit_num_intl(out, 21, 28)
        | bit_num_intl(out, 10, 29)
        | bit_num_intl(out, 3, 30)
        | bit_num_intl(out, 24, 31)
}

fn des_crypt_block(input: &[u8; 8], schedule: &[[u8; 6]; 16]) -> [u8; 8] {
    let mut state = ip(input);
    for round in schedule.iter().take(15) {
        let t = state[1];
        state[1] = f_func(state[1], round) ^ state[0];
        state[0] = t;
    }
    state[0] ^= f_func(state[1], &schedule[15]);
    inv_ip(&state)
}

fn three_des_key_setup(decrypt: bool) -> [[[u8; 6]; 16]; 3] {
    let key: Vec<u32> = QRC_KEY.iter().map(|&b| b as u32).collect();
    let mut schedule = [[[0u8; 6]; 16]; 3];
    if decrypt {
        des_key_setup(&key[0..8], &mut schedule[2], true);
        des_key_setup(&key[8..16], &mut schedule[1], false);
        des_key_setup(&key[16..24], &mut schedule[0], true);
    } else {
        des_key_setup(&key[0..8], &mut schedule[0], false);
        des_key_setup(&key[8..16], &mut schedule[1], true);
        des_key_setup(&key[16..24], &mut schedule[2], false);
    }
    schedule
}

fn three_des_crypt_block(input: &[u8; 8], schedule: &[[[u8; 6]; 16]; 3]) -> [u8; 8] {
    let b1 = des_crypt_block(input, &schedule[0]);
    let b2 = des_crypt_block(&b1, &schedule[1]);
    des_crypt_block(&b2, &schedule[2])
}

/// Decrypt raw QRC binary payload (custom 3DES ECB + Zlib decompress).
pub fn decode_qrc_bytes(mut data: &[u8]) -> Result<String> {
    if data.starts_with(b"[offset:0]\n") {
        data = &data[11..];
    }
    if data.is_empty() {
        return Ok(String::new());
    }

    let schedule = three_des_key_setup(true);
    let mut decrypted = Vec::with_capacity(data.len());
    for chunk in data.chunks(8) {
        let mut block = [0u8; 8];
        block[..chunk.len()].copy_from_slice(chunk);
        let out = three_des_crypt_block(&block, &schedule);
        decrypted.extend_from_slice(&out[..chunk.len()]);
    }

    const MAX_QRC_DECOMPRESSED_BYTES: u64 = 4 * 1024 * 1024;
    let zr = ZlibDecoder::new(decrypted.as_slice());
    let mut plain = Vec::new();
    zr.take(MAX_QRC_DECOMPRESSED_BYTES + 1)
        .read_to_end(&mut plain)
        .map_err(|e| MiaosicError::Crypto(format!("QRC zlib decompress failed: {e}")))?;
    if (plain.len() as u64) > MAX_QRC_DECOMPRESSED_BYTES {
        return Err(MiaosicError::Crypto(
            "QRC decompressed payload exceeds 4 MiB safety cap".into(),
        ));
    }

    let slice = if plain.starts_with(&[0xEF, 0xBB, 0xBF]) {
        &plain[3..]
    } else {
        &plain[..]
    };
    Ok(String::from_utf8_lossy(slice).into_owned())
}

/// Decrypt hex-encoded QRC string returned by QQ Music `GetPlayLyricInfo` (`crypt=1`).
pub fn decode_qrc_hex(hex_str: &str) -> Result<String> {
    let raw = hex::decode(hex_str.trim())
        .map_err(|e| MiaosicError::Crypto(format!("QRC hex decode failed: {e}")))?;
    decode_qrc_bytes(&raw)
}

#[cfg(test)]
pub(crate) fn encode_qrc_hex(plain_text: &str) -> String {
    use flate2::write::ZlibEncoder;
    use flate2::Compression;
    use std::io::Write;

    let mut enc = ZlibEncoder::new(Vec::new(), Compression::default());
    enc.write_all(plain_text.as_bytes()).unwrap();
    let mut compressed = enc.finish().unwrap();
    while compressed.len() % 8 != 0 {
        compressed.push(0);
    }

    let schedule = three_des_key_setup(false);
    let mut out = Vec::with_capacity(compressed.len());
    for chunk in compressed.chunks(8) {
        let mut block = [0u8; 8];
        block.copy_from_slice(chunk);
        let enc_blk = three_des_crypt_block(&block, &schedule);
        out.extend_from_slice(&enc_blk);
    }
    hex::encode_upper(out)
}

fn xml_content_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r#"(?s)LyricContent="([^"]*)""#).expect("valid qrc xml content regex")
    })
}

fn qrc_line_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^\[(\d+),(\d+)\](.*)$").expect("valid qrc line regex"))
}

fn qrc_word_tag_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"\((-?\d+),(-?\d+)(?:,-?\d+)?\)").expect("valid qrc word tag regex"))
}

fn qrc_offset_tag_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?i)^\[offset\s*:\s*([+-]?\d+)\s*\]$").expect("valid qrc offset regex"))
}

const MAX_KANA_TAG_BYTES: usize = 256 * 1024;
const KANA_TAG_PREFIX: &str = "[kana:";
const QRC_LYRIC_CONTENT_MARKER: &str = "LyricContent=\"";

#[derive(Debug, Clone)]
struct KanaEntry {
    count: usize,
    ruby: String,
}

#[derive(Debug, Clone)]
struct SubToken {
    text: String,
    first: char,
}

#[derive(Default)]
struct KanaCollector {
    seen: bool,
    invalid: bool,
    total_bytes: usize,
    items: Vec<KanaEntry>,
}

impl KanaCollector {
    fn feed(&mut self, line: &str) -> bool {
        let mut s = line.trim();
        if s.starts_with('<') {
            if let Some(idx) = s.find(QRC_LYRIC_CONTENT_MARKER) {
                s = &s[idx + QRC_LYRIC_CONTENT_MARKER.len()..];
            }
        }
        let Some(rest) = s.strip_prefix(KANA_TAG_PREFIX) else {
            return false;
        };
        self.seen = true;
        if self.invalid {
            return true;
        }
        let Some(end) = rest.rfind(']') else {
            self.fail();
            return true;
        };
        let body = &rest[..end];
        if body.len() > MAX_KANA_TAG_BYTES.saturating_sub(self.total_bytes) {
            self.fail();
            return true;
        }
        self.total_bytes += body.len();
        match parse_kana_tag(body) {
            Some(parsed) => self.items.extend(parsed),
            None => self.fail(),
        }
        true
    }

    fn fail(&mut self) {
        self.invalid = true;
        self.items.clear();
    }

    fn entries(&self) -> Option<&[KanaEntry]> {
        if self.invalid || self.items.is_empty() {
            None
        } else {
            Some(&self.items)
        }
    }
}

fn is_kana_reading_char(c: char) -> bool {
    let cp = c as u32;
    (0x3041..=0x30FE).contains(&cp)
}

fn skip_kana_timing(bytes: &[u8], mut i: usize) -> Option<usize> {
    if i >= bytes.len() || bytes[i] != b'(' {
        return None;
    }
    i += 1;
    let start1 = i;
    while i < bytes.len() && bytes[i].is_ascii_digit() {
        i += 1;
    }
    let d1 = i - start1;
    if !(1..=9).contains(&d1) {
        return None;
    }
    if i >= bytes.len() || bytes[i] != b',' {
        return None;
    }
    i += 1;
    let start2 = i;
    while i < bytes.len() && bytes[i].is_ascii_digit() {
        i += 1;
    }
    let d2 = i - start2;
    if !(1..=9).contains(&d2) {
        return None;
    }
    if i >= bytes.len() || bytes[i] != b')' {
        return None;
    }
    Some(i + 1)
}

/// Parse a QQ QRC `[kana:...]` body into ordered `(kanji_count, ruby)` entries.
/// Supports both plain `[kana:1ゆめ2かな]` and timed `[kana:1ゆ(100,200)め(300,200)]` forms,
/// as well as bare skip digits (`1` followed directly by another digit or end-of-tag).
fn parse_kana_tag(body: &str) -> Option<Vec<KanaEntry>> {
    if body.is_empty() {
        return Some(Vec::new());
    }
    let bytes = body.as_bytes();
    let mut entries = Vec::new();
    let mut i = 0usize;

    while i < body.len() {
        let ch = body[i..].chars().next()?;
        if !('1'..='9').contains(&ch) {
            return None;
        }
        let count = (ch as u8 - b'0') as usize;
        i += ch.len_utf8();

        if i >= body.len() {
            entries.push(KanaEntry {
                count,
                ruby: String::new(),
            });
            break;
        }

        let next = body[i..].chars().next()?;
        if ('1'..='9').contains(&next) {
            entries.push(KanaEntry {
                count,
                ruby: String::new(),
            });
            continue;
        }
        if !is_kana_reading_char(next) {
            return None;
        }

        let mut ruby = String::new();
        let after_first = i + next.len_utf8();
        if after_first < bytes.len() && bytes[after_first] == b'(' {
            while i < body.len() {
                let kr = body[i..].chars().next()?;
                if !is_kana_reading_char(kr) {
                    break;
                }
                ruby.push(kr);
                i += kr.len_utf8();
                i = skip_kana_timing(bytes, i)?;
            }
        } else {
            while i < body.len() {
                let kr = body[i..].chars().next()?;
                if !is_kana_reading_char(kr) {
                    break;
                }
                ruby.push(kr);
                i += kr.len_utf8();
            }
        }

        if i < body.len() {
            let tail = body[i..].chars().next()?;
            if !('1'..='9').contains(&tail) {
                return None;
            }
        }
        entries.push(KanaEntry { count, ruby });
    }

    Some(entries)
}

fn is_sub_token_digit(c: char) -> bool {
    c.is_ascii_digit() || ('\u{FF10}'..='\u{FF19}').contains(&c)
}

/// Target characters counted by QQ `[kana:]` cursor: `々`, fullwidth digits `０..９`,
/// CJK Unified Ideographs (`U+4E00..=U+9FBB`), and CJK Extension A (`U+3400..=U+4DB5`).
/// Halfwidth ASCII digits `'0'..='9'` are NOT targets.
fn is_kana_target(c: char) -> bool {
    let cp = c as u32;
    cp == 0x3005
        || (0xFF10..=0xFF19).contains(&cp)
        || (0x4E00..=0x9FBB).contains(&cp)
        || (0x3400..=0x4DB5).contains(&cp)
}

fn sub_tokenize(s: &str) -> Vec<SubToken> {
    let mut toks = Vec::new();
    let mut chars = s.char_indices().peekable();
    while let Some((start, first)) = chars.next() {
        let mut end = start + first.len_utf8();
        if is_sub_token_digit(first) {
            while let Some(&(idx, next_c)) = chars.peek() {
                if !is_sub_token_digit(next_c) {
                    break;
                }
                end = idx + next_c.len_utf8();
                chars.next();
            }
        }
        toks.push(SubToken {
            text: s[start..end].to_string(),
            first,
        });
    }
    toks
}

fn same_target_sub_tokens(a: &[SubToken], b: &[SubToken]) -> bool {
    let mut i = 0usize;
    let mut j = 0usize;
    loop {
        while i < a.len() && !is_kana_target(a[i].first) {
            i += 1;
        }
        while j < b.len() && !is_kana_target(b[j].first) {
            j += 1;
        }
        if i == a.len() || j == b.len() {
            return i == a.len() && j == b.len();
        }
        if a[i].text != b[j].text {
            return false;
        }
        i += 1;
        j += 1;
    }
}

fn is_qrc_xml_closing_tail(tail: &str) -> bool {
    matches!(
        tail.trim(),
        "\"/>" | "\"/></LyricInfo>" | "\"/></LyricInfo></QrcInfos>"
    )
}

/// Align `[kana:]` entries across all song lines with strict whole-song target cursor conservation.
/// If any mismatch occurs anywhere in the song, leaves every line's `furigana` empty so misaligned
/// ruby annotations are never rendered.
fn attach_furigana(lines: &mut [LyricLine], entries: &[KanaEntry]) -> bool {
    for l in lines.iter_mut() {
        l.furigana.clear();
    }
    if entries.is_empty() || lines.is_empty() {
        return entries.is_empty();
    }

    let mut candidates: Vec<Vec<FuriganaSegment>> = Vec::with_capacity(lines.len());
    let mut cursor = 0usize;

    for line in lines.iter() {
        let (toks, effective_text) = if !line.words.is_empty() {
            let words_text: String = line.words.iter().map(|w| w.text.as_str()).collect();
            let trimmed_words = words_text.trim();
            let effective = if trimmed_words != line.text
                && line.text.starts_with(trimmed_words)
                && is_qrc_xml_closing_tail(&line.text[trimmed_words.len()..])
            {
                trimmed_words.to_string()
            } else {
                line.text.clone()
            };
            let w_toks = sub_tokenize(&words_text);
            let e_toks = sub_tokenize(&effective);
            if trimmed_words != effective.as_str() && !same_target_sub_tokens(&w_toks, &e_toks) {
                return false;
            }
            (e_toks, effective)
        } else {
            (sub_tokenize(&line.text), line.text.clone())
        };

        let mut segs: Vec<FuriganaSegment> = Vec::new();
        let mut plain = String::new();
        let mut line_has_ruby = false;

        let flush_plain = |plain: &mut String, segs: &mut Vec<FuriganaSegment>| {
            if !plain.is_empty() {
                segs.push(FuriganaSegment {
                    text: std::mem::take(plain),
                    ruby: None,
                });
            }
        };

        let mut t_idx = 0usize;
        while t_idx < toks.len() {
            let tok = &toks[t_idx];
            if !is_kana_target(tok.first) {
                plain.push_str(&tok.text);
                t_idx += 1;
                continue;
            }
            if cursor >= entries.len() {
                return false;
            }
            let ent = &entries[cursor];
            cursor += 1;
            if ent.count == 0 {
                return false;
            }

            let mut base = String::new();
            let mut matched = 0usize;
            let mut cur = t_idx;
            while matched < ent.count {
                if cur >= toks.len() || !is_kana_target(toks[cur].first) {
                    return false;
                }
                for ch in toks[cur].text.chars() {
                    if is_kana_target(ch) {
                        matched += 1;
                    }
                }
                base.push_str(&toks[cur].text);
                cur += 1;
            }

            if ent.ruby.is_empty() {
                plain.push_str(&base);
            } else {
                flush_plain(&mut plain, &mut segs);
                line_has_ruby = true;
                segs.push(FuriganaSegment {
                    text: base,
                    ruby: Some(ent.ruby.clone()),
                });
            }
            t_idx = cur;
        }
        flush_plain(&mut plain, &mut segs);

        // Trim leading/trailing whitespace on boundary plain segments so concatenated text matches `effective_text`
        if line_has_ruby {
            let joined: String = segs.iter().map(|s| s.text.as_str()).collect();
            if joined.trim() == effective_text.trim() {
                if let Some(first) = segs.first_mut() {
                    if first.ruby.is_none() {
                        first.text = first.text.trim_start().to_string();
                    }
                }
                if let Some(last) = segs.last_mut() {
                    if last.ruby.is_none() {
                        last.text = last.text.trim_end().to_string();
                    }
                }
                segs.retain(|s| !s.text.is_empty());
                candidates.push(segs);
            } else {
                candidates.push(Vec::new());
            }
        } else {
            candidates.push(Vec::new());
        }
    }

    if cursor != entries.len() {
        return false;
    }

    for (line, segs) in lines.iter_mut().zip(candidates) {
        line.furigana = segs;
    }
    true
}

fn unescape_xml_attr(s: &str) -> String {
    s.replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&amp;", "&")
        .replace("&#10;", "\n")
        .replace("&#13;", "")
}

/// Extract the decrypted QRC body text from XML `<QrcInfos>...LyricContent="..."` wrapper if present.
pub fn extract_qrc_body(raw: &str) -> String {
    let cleaned = raw.trim_start_matches('\u{FEFF}');
    if let Some(cap) = xml_content_regex().captures(cleaned) {
        unescape_xml_attr(cap.get(1).map(|m| m.as_str()).unwrap_or_default())
    } else {
        cleaned.to_string()
    }
}

/// Parse decrypted QQ QRC XML/karaoke text into rich `LyricLine`s preserving:
/// - line `time` and `end_time`
/// - absolute word-level karaoke timings (`word(start_ms,dur_ms)`)
/// - `[kana:...]` Japanese furigana annotations (with whole-song target-char cursor conservation)
///
/// Returns `None` if no QRC `[start_ms,dur_ms]` lines were present (so caller can fall back to LRC).
pub fn parse_qrc_rich(raw: &str) -> Option<Vec<LyricLine>> {
    let body = extract_qrc_body(raw);
    let line_re = qrc_line_regex();
    let word_re = qrc_word_tag_regex();
    let offset_re = qrc_offset_tag_regex();

    let mut offset_secs = 0.0f64;
    let mut kana_collector = KanaCollector::default();
    let mut parsed_lines: Vec<LyricLine> = Vec::new();
    let mut matched_any = false;

    for raw_line in body.lines() {
        let trimmed = raw_line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if kana_collector.feed(trimmed) {
            continue;
        }
        if let Some(cap) = offset_re.captures(trimmed) {
            if let Ok(ms) = cap.get(1).map(|m| m.as_str()).unwrap_or("0").parse::<i64>() {
                let clamped = ms.clamp(-600_000, 600_000);
                offset_secs = -(clamped as f64) / 1000.0;
            }
            continue;
        }
        let Some(cap) = line_re.captures(trimmed) else {
            continue;
        };
        matched_any = true;
        let start_ms: u64 = cap
            .get(1)
            .and_then(|m| m.as_str().parse().ok())
            .unwrap_or(0);
        let dur_ms: u64 = cap
            .get(2)
            .and_then(|m| m.as_str().parse().ok())
            .unwrap_or(0);
        let content = cap.get(3).map(|m| m.as_str()).unwrap_or_default();

        let time = ((start_ms as f64) / 1000.0 + offset_secs).max(0.0);
        let end_time = if dur_ms > 0 {
            Some((((start_ms.saturating_add(dur_ms)) as f64) / 1000.0 + offset_secs).max(time))
        } else {
            None
        };

        let mut words = Vec::new();
        let mut full_text = String::new();
        let mut last_end = 0usize;

        for word_cap in word_re.captures_iter(content) {
            let full_match = word_cap.get(0).unwrap();
            let seg = &content[last_end..full_match.start()];
            last_end = full_match.end();

            let w_start_ms: i64 = word_cap
                .get(1)
                .and_then(|m| m.as_str().parse().ok())
                .unwrap_or(-1);
            let w_dur_ms: i64 = word_cap
                .get(2)
                .and_then(|m| m.as_str().parse().ok())
                .unwrap_or(-1);

            if !seg.is_empty() {
                full_text.push_str(seg);
                if w_start_ms >= 0 && w_dur_ms >= 0 {
                    words.push(LyricWord {
                        start: ((w_start_ms as f64) / 1000.0 + offset_secs).max(0.0),
                        duration: (w_dur_ms as f64) / 1000.0,
                        text: seg.to_string(),
                    });
                }
            }
        }

        if last_end < content.len() {
            let tail = &content[last_end..];
            if !is_qrc_xml_closing_tail(tail) {
                full_text.push_str(tail);
            }
        }

        let clean_text = full_text.trim().to_string();
        let final_end = end_time.or_else(|| words.last().map(|w| w.start + w.duration));

        parsed_lines.push(LyricLine {
            time,
            end_time: final_end,
            text: clean_text,
            words,
            roma_words: Vec::new(),
            furigana: Vec::new(),
        });
    }

    if !matched_any || parsed_lines.is_empty() {
        return None;
    }

    if let Some(entries) = kana_collector.entries() {
        let _ = attach_furigana(&mut parsed_lines, entries);
    }

    parsed_lines.sort_by(|a, b| {
        a.display_start()
            .total_cmp(&b.display_start())
            .then_with(|| a.time.total_cmp(&b.time))
    });

    Some(parsed_lines)
}

/// Convert decrypted QRC XML or karaoke-timed lines into standard `[MM:SS.mmm]text` LRC format.
/// If the text is already standard LRC, it is returned unchanged.
pub fn normalize_qrc_to_lrc(raw: &str) -> String {
    let body = if let Some(cap) = xml_content_regex().captures(raw) {
        unescape_xml_attr(cap.get(1).map(|m| m.as_str()).unwrap_or_default())
    } else {
        raw.to_string()
    };

    let line_re = qrc_line_regex();
    let word_re = qrc_word_tag_regex();
    let mut converted_any = false;
    let mut out_lines = Vec::new();

    for line in body.lines() {
        let trimmed = line.trim();
        if let Some(cap) = line_re.captures(trimmed) {
            converted_any = true;
            let start_ms: u64 = cap
                .get(1)
                .and_then(|m| m.as_str().parse().ok())
                .unwrap_or(0);
            let mins = start_ms / 60_000;
            let secs = (start_ms % 60_000) / 1_000;
            let ms = start_ms % 1_000;
            let content = cap.get(3).map(|m| m.as_str()).unwrap_or_default();
            let clean = word_re.replace_all(content, "").trim().to_string();
            out_lines.push(format!("[{mins:02}:{secs:02}.{ms:03}]{clean}"));
        } else {
            out_lines.push(trimmed.to_string());
        }
    }

    if converted_any {
        out_lines.join("\n")
    } else {
        body
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn qrc_3des_zlib_roundtrip_works() {
        let sample = "[00:01.00]晴天 - 周杰伦\n[00:05.50]故事的小黄花\n";
        let encoded_hex = encode_qrc_hex(sample);
        let decoded = decode_qrc_hex(&encoded_hex).expect("qrc decode should succeed");
        assert_eq!(decoded, sample);
    }

    #[test]
    fn normalizes_qrc_xml_karaoke_to_lrc() {
        let xml = r#"<?xml version="1.0" encoding="utf-8"?>
<QrcInfos><LyricInfo LyricCount="1"><Lyric_1 LyricType="1" LyricContent="[12340,3200]故(12340,300)事(12640,300)的(12940,300)小(13240,300)黄(13540,300)花(13840,300)&#10;[16500,2000]从(16500,400)出(16900,400)生(17300,400)那(17700,400)年(18100,400)就(18500,400)飘(18900,400)着(19300,400)"/></LyricInfo></QrcInfos>"#;
        let lrc = normalize_qrc_to_lrc(xml);
        assert!(lrc.contains("[00:12.340]故事的小黄花"), "got: {lrc}");
        assert!(lrc.contains("[00:16.500]从出生那年就飘着"), "got: {lrc}");
    }

    #[test]
    fn parse_qrc_rich_preserves_word_timings_and_kana_furigana() {
        let xml = r#"<?xml version="1.0" encoding="utf-8"?>
<QrcInfos><LyricInfo LyricCount="1"><Lyric_1 LyricType="1" LyricContent="[kana:1ゆ(1000,150)め(1150,150)2かなし1]&#10;[1000,2000]夢(1000,300)な(1300,200)ら(1500,200)ば(1700,300)12&#10;[4000,2500]悲哀(4000,800)と(4800,200)星(5000,500)"/></LyricInfo></QrcInfos>"#;
        let lines = parse_qrc_rich(xml).expect("rich qrc should parse");
        assert_eq!(lines.len(), 2);

        // Line 0: words + furigana (`夢` -> `ゆめ`, ASCII `12` NOT a kana target!)
        assert_eq!(lines[0].text, "夢ならば12");
        assert!((lines[0].time - 1.0).abs() < 1e-4);
        assert!((lines[0].end_time.unwrap() - 3.0).abs() < 1e-4);
        assert_eq!(lines[0].words.len(), 4);
        assert_eq!(lines[0].words[0].text, "夢");
        assert!((lines[0].words[0].start - 1.0).abs() < 1e-4);
        assert!((lines[0].words[0].duration - 0.3).abs() < 1e-4);
        assert_eq!(
            lines[0].furigana,
            vec![
                FuriganaSegment { text: "夢".into(), ruby: Some("ゆめ".into()) },
                FuriganaSegment { text: "ならば12".into(), ruby: None },
            ]
        );

        // Line 1: `悲哀` -> `かなし`, `と星` -> plain (skip entry `1` consumed `星` without ruby!)
        assert_eq!(
            lines[1].furigana,
            vec![
                FuriganaSegment { text: "悲哀".into(), ruby: Some("かなし".into()) },
                FuriganaSegment { text: "と星".into(), ruby: None },
            ]
        );
    }

    #[test]
    fn parse_qrc_rich_degrades_safely_on_mismatched_kana_cursor() {
        // Only 1 kana entry (`1ゆめ`) for 2 kanji targets (`夢`, `星`) -> cursor mismatch -> furigana cleared, words preserved!
        let xml = "[kana:1ゆめ]\n[1000,2000]夢(1000,300)と(1300,200)星(1500,500)\n";
        let lines = parse_qrc_rich(xml).expect("rich qrc should parse");
        assert_eq!(lines.len(), 1);
        assert_eq!(lines[0].words.len(), 3);
        assert!(lines[0].furigana.is_empty(), "mismatched kana cursor must safely drop furigana");
    }
}

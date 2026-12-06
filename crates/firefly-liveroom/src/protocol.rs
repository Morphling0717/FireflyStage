use bytes::{Buf, BufMut, BytesMut};
use flate2::read::ZlibDecoder;
use serde::{Deserialize, Serialize};
use std::io::Read;

pub const HEADER_LEN: u16 = 16;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u16)]
pub enum ProtoVer {
    PlainJson = 0,
    HeartbeatInt = 1,
    Zlib = 2,
    Brotli = 3,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u32)]
pub enum OpCode {
    Heartbeat = 2,
    HeartbeatReply = 3,
    Message = 5,
    Auth = 7,
    AuthReply = 8,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AuthPayload {
    pub uid: u64,
    pub roomid: u64,
    pub protover: u16,
    pub platform: String,
    #[serde(rename = "type")]
    pub client_type: u8,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub key: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub buvid: String,
}

#[derive(Debug, Clone)]
pub enum DecodedPacket {
    HeartbeatReply { popularity: u32 },
    AuthReply { code: i64 },
    JsonCommand(serde_json::Value),
}

pub fn encode_packet(proto: ProtoVer, op: OpCode, seq: u32, body: &[u8]) -> Vec<u8> {
    let total_len = (HEADER_LEN as usize + body.len()) as u32;
    let mut buf = BytesMut::with_capacity(total_len as usize);
    buf.put_u32(total_len);
    buf.put_u16(HEADER_LEN);
    buf.put_u16(proto as u16);
    buf.put_u32(op as u32);
    buf.put_u32(seq);
    buf.put_slice(body);
    buf.to_vec()
}

pub fn encode_auth_packet(payload: &AuthPayload) -> Vec<u8> {
    let body = serde_json::to_vec(payload).unwrap_or_default();
    encode_packet(ProtoVer::HeartbeatInt, OpCode::Auth, 1, &body)
}

pub fn encode_heartbeat_packet(seq: u32) -> Vec<u8> {
    encode_packet(ProtoVer::HeartbeatInt, OpCode::Heartbeat, seq, b"[object Object]")
}

/// Recursively decode one or more concatenated Bilibili live packets, decompressing Zlib & Brotli.
pub fn decode_packets(raw: &[u8]) -> Vec<DecodedPacket> {
    let mut out = Vec::new();
    decode_recursive(raw, &mut out, 0);
    out
}

/// Safety ceiling on decompressed Zlib / Brotli payload per packet (4 MiB) to prevent OOM bombs.
const MAX_DECOMPRESSED_PACKET_BYTES: u64 = 4 * 1024 * 1024;

fn decode_recursive(mut slice: &[u8], out: &mut Vec<DecodedPacket>, depth: u8) {
    if depth > 4 {
        return;
    }
    while slice.len() >= HEADER_LEN as usize {
        let mut hdr = &slice[..HEADER_LEN as usize];
        let total_len = hdr.get_u32() as usize;
        let header_len = hdr.get_u16() as usize;
        let proto_ver = hdr.get_u16();
        let op = hdr.get_u32();
        let _seq = hdr.get_u32();

        if total_len < header_len || total_len > slice.len() || header_len < HEADER_LEN as usize {
            break;
        }
        let body = &slice[header_len..total_len];
        slice = &slice[total_len..];

        match op {
            3 => {
                if body.len() >= 4 {
                    let pop = u32::from_be_bytes([body[0], body[1], body[2], body[3]]);
                    out.push(DecodedPacket::HeartbeatReply { popularity: pop });
                }
            }
            8 => {
                let code = serde_json::from_slice::<serde_json::Value>(body)
                    .ok()
                    .and_then(|v| v["code"].as_i64())
                    .unwrap_or(-1);
                out.push(DecodedPacket::AuthReply { code });
            }
            5 => match proto_ver {
                0 => {
                    if let Ok(json) = serde_json::from_slice::<serde_json::Value>(body) {
                        out.push(DecodedPacket::JsonCommand(json));
                    }
                }
                2 => {
                    let dec = ZlibDecoder::new(body);
                    let mut decompressed = Vec::new();
                    if dec
                        .take(MAX_DECOMPRESSED_PACKET_BYTES + 1)
                        .read_to_end(&mut decompressed)
                        .is_ok()
                        && (decompressed.len() as u64) <= MAX_DECOMPRESSED_PACKET_BYTES
                    {
                        decode_recursive(&decompressed, out, depth + 1);
                    }
                }
                3 => {
                    let dec = brotli::Decompressor::new(body, 4096);
                    let mut decompressed = Vec::new();
                    if dec
                        .take(MAX_DECOMPRESSED_PACKET_BYTES + 1)
                        .read_to_end(&mut decompressed)
                        .is_ok()
                        && (decompressed.len() as u64) <= MAX_DECOMPRESSED_PACKET_BYTES
                    {
                        decode_recursive(&decompressed, out, depth + 1);
                    }
                }
                _ => {}
            },
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::write::ZlibEncoder;
    use flate2::Compression;
    use std::io::Write;

    #[test]
    fn encodes_and_decodes_zlib_nested_danmaku_packet() {
        let cmd = serde_json::json!({
            "cmd": "DANMU_MSG",
            "info": [
                [],
                "点歌 夜曲",
                [123456, "萤火观众", 0, 0, 0, 10000, 1, ""],
                [12, "萤火牌", "主播", 10001],
                [],
                [],
                0,
                3
            ]
        });
        let inner = encode_packet(
            ProtoVer::PlainJson,
            OpCode::Message,
            1,
            &serde_json::to_vec(&cmd).unwrap(),
        );
        let mut enc = ZlibEncoder::new(Vec::new(), Compression::default());
        enc.write_all(&inner).unwrap();
        let compressed = enc.finish().unwrap();
        let outer = encode_packet(ProtoVer::Zlib, OpCode::Message, 1, &compressed);

        let decoded = decode_packets(&outer);
        assert_eq!(decoded.len(), 1);
        match &decoded[0] {
            DecodedPacket::JsonCommand(val) => {
                assert_eq!(val["cmd"], "DANMU_MSG");
                assert_eq!(val["info"][1], "点歌 夜曲");
            }
            other => panic!("unexpected packet: {other:?}"),
        }
    }

    #[test]
    fn encodes_and_decodes_brotli_nested_packet() {
        let cmd = serde_json::json!({"cmd": "SEND_GIFT", "data": {"giftName": "辣条"}});
        let inner = encode_packet(
            ProtoVer::PlainJson,
            OpCode::Message,
            1,
            &serde_json::to_vec(&cmd).unwrap(),
        );
        let mut compressed = Vec::new();
        {
            let mut writer = brotli::CompressorWriter::new(&mut compressed, 4096, 4, 22);
            writer.write_all(&inner).unwrap();
        }
        let outer = encode_packet(ProtoVer::Brotli, OpCode::Message, 1, &compressed);
        let decoded = decode_packets(&outer);
        assert_eq!(decoded.len(), 1);
        match &decoded[0] {
            DecodedPacket::JsonCommand(val) => assert_eq!(val["cmd"], "SEND_GIFT"),
            other => panic!("unexpected packet: {other:?}"),
        }
    }

    #[test]
    fn rejects_zlib_decompression_bomb_and_malformed_auth_reply() {
        // 5 MiB of zeros compresses into ~5 KiB via zlib — must be rejected at the 4 MiB ceiling
        let huge_payload = vec![0u8; 5 * 1024 * 1024];
        let mut enc = ZlibEncoder::new(Vec::new(), Compression::best());
        enc.write_all(&huge_payload).unwrap();
        let bomb_bytes = enc.finish().unwrap();
        let outer = encode_packet(ProtoVer::Zlib, OpCode::Message, 1, &bomb_bytes);
        let decoded = decode_packets(&outer);
        assert!(
            decoded.is_empty(),
            "decompression bomb > 4 MiB must be dropped cleanly"
        );

        // Malformed AuthReply body must decode as failure (-1), never 0
        let bad_auth = encode_packet(ProtoVer::PlainJson, OpCode::AuthReply, 1, b"not-json");
        let decoded_auth = decode_packets(&bad_auth);
        assert_eq!(decoded_auth.len(), 1);
        match decoded_auth[0] {
            DecodedPacket::AuthReply { code } => assert_eq!(code, -1),
            ref other => panic!("expected AuthReply, got {other:?}"),
        }
    }
}

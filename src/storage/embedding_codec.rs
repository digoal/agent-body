//! 紧凑二进制 Base64 向量编解码器（用于 PG TEXT / DuckDB VARCHAR 向量存储瘦身与向后兼容）。
//!
//! 写入编码：
//! - 空向量 `[]` 保持 `"[]"`，确保 `embedding IS NOT NULL AND embedding != '' AND embedding != '[]'` 等 SQL 谓词无缝工作。
//! - 非空向量编码为 `"f32le:<base64>"`（小端 IEEE-754 4 字节流），较 JSON 文本阵列缩减约 55%~65% 存储体积。
//!
//! 读取解码（双模向后兼容）：
//! - `"f32le:<base64>"` -> 解析 Base64 并按 4 字节小端还原 `Vec<f32>`；
//! - 历史 JSON 数组 `"[0.1, 0.2, ...]"` -> 兼容 `serde_json::from_str::<Vec<f32>>`；
//! - 空字符串或 `"[]"` -> 空 `Vec<f32>`。

const B64_ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

/// 将字节切片编码为标准带填充（RFC 4648）Base64 字符串。
fn base64_encode(input: &[u8]) -> String {
    if input.is_empty() {
        return String::new();
    }
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = if chunk.len() > 1 { chunk[1] as u32 } else { 0 };
        let b2 = if chunk.len() > 2 { chunk[2] as u32 } else { 0 };
        let triple = (b0 << 16) | (b1 << 8) | b2;

        out.push(B64_ALPHABET[((triple >> 18) & 0x3f) as usize] as char);
        out.push(B64_ALPHABET[((triple >> 12) & 0x3f) as usize] as char);
        out.push(if chunk.len() > 1 {
            B64_ALPHABET[((triple >> 6) & 0x3f) as usize] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            B64_ALPHABET[(triple & 0x3f) as usize] as char
        } else {
            '='
        });
    }
    out
}

/// 解码标准 RFC 4648 Base64 字符串；遇到非法字符或错误填充返回 `None`。
fn base64_decode(s: &str) -> Option<Vec<u8>> {
    let raw = s.as_bytes();
    if raw.is_empty() {
        return Some(Vec::new());
    }
    if !raw.len().is_multiple_of(4) {
        return None;
    }

    let val = |b: u8| -> Option<u32> {
        match b {
            b'A'..=b'Z' => Some((b - b'A') as u32),
            b'a'..=b'z' => Some((b - b'a' + 26) as u32),
            b'0'..=b'9' => Some((b - b'0' + 52) as u32),
            b'+' => Some(62),
            b'/' => Some(63),
            _ => None,
        }
    };

    let mut out = Vec::with_capacity((raw.len() / 4) * 3);
    for (idx, quad) in raw.as_chunks::<4>().0.iter().enumerate() {
        let is_last = (idx + 1) * 4 == raw.len();
        let pad = usize::from(quad[2] == b'=') + usize::from(quad[3] == b'=');
        if pad > 0 && !is_last {
            return None;
        }
        if quad[0] == b'=' || quad[1] == b'=' || (quad[2] == b'=' && quad[3] != b'=') {
            return None;
        }
        let v0 = val(quad[0])?;
        let v1 = val(quad[1])?;
        let v2 = if quad[2] == b'=' { 0 } else { val(quad[2])? };
        let v3 = if quad[3] == b'=' { 0 } else { val(quad[3])? };
        let triple = (v0 << 18) | (v1 << 12) | (v2 << 6) | v3;

        out.push(((triple >> 16) & 0xff) as u8);
        if quad[2] != b'=' {
            out.push(((triple >> 8) & 0xff) as u8);
        }
        if quad[3] != b'=' {
            out.push((triple & 0xff) as u8);
        }
    }
    Some(out)
}

/// 将 `f32` 向量编码为紧凑文本表示（空向量返回 `"[]"`，非空返回 `"f32le:<base64>"`）。
pub(crate) fn encode_embedding_compact_str(embedding: &[f32]) -> String {
    if embedding.is_empty() {
        return "[]".to_string();
    }
    let mut bytes = Vec::with_capacity(embedding.len() * 4);
    for &v in embedding {
        bytes.extend_from_slice(&v.to_le_bytes());
    }
    format!("f32le:{}", base64_encode(&bytes))
}

/// 双模解码向量文本：优先识别 `"f32le:<base64>"`，并向后兼容历史 JSON 数组 `"[...]"`。
pub(crate) fn decode_embedding_compact_str(raw: &str) -> Vec<f32> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed == "[]" {
        return Vec::new();
    }
    if let Some(b64) = trimmed.strip_prefix("f32le:") {
        if let Some(bytes) = base64_decode(b64) {
            if bytes.len().is_multiple_of(4) {
                return bytes
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .map(|c| f32::from_le_bytes(*c))
                    .collect();
            }
        }
        return Vec::new();
    }
    serde_json::from_str::<Vec<f32>>(trimmed).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_embedding_encodes_as_json_empty_array_and_decodes_empty() {
        assert_eq!(encode_embedding_compact_str(&[]), "[]");
        assert!(decode_embedding_compact_str("").is_empty());
        assert!(decode_embedding_compact_str("[]").is_empty());
        assert!(decode_embedding_compact_str("  []  ").is_empty());
    }

    #[test]
    fn compact_f32le_round_trips_exact_ieee754_values() {
        let vec = vec![0.125_f32, -2.5, 0.0, 1.2345678, -0.00042];
        let encoded = encode_embedding_compact_str(&vec);
        assert!(encoded.starts_with("f32le:"));
        let decoded = decode_embedding_compact_str(&encoded);
        assert_eq!(decoded, vec);
    }

    #[test]
    fn legacy_json_embedding_remains_decodable() {
        let decoded = decode_embedding_compact_str("[0.1, -2.5, 3.0]");
        assert_eq!(decoded, vec![0.1_f32, -2.5, 3.0]);
    }

    #[test]
    fn malformed_input_returns_empty_without_panic() {
        assert!(decode_embedding_compact_str("f32le:not-valid!").is_empty());
        assert!(decode_embedding_compact_str("f32le:QUI=").is_empty()); // 2 bytes != 4*n
        assert!(decode_embedding_compact_str("{not-a-vec}").is_empty());
    }

    #[test]
    fn compact_encoding_shrinks_768d_vector_by_more_than_half() {
        let vec: Vec<f32> = (0..768).map(|i| ((i as f32 + 1.0) * 0.1234567).sin()).collect();
        let json_len = serde_json::to_string(&vec).expect("json").len();
        let compact_len = encode_embedding_compact_str(&vec).len();
        assert!(
            compact_len * 2 < json_len,
            "compact={compact_len} should be <50% of json={json_len}"
        );
        assert_eq!(decode_embedding_compact_str(&encode_embedding_compact_str(&vec)), vec);
    }
}

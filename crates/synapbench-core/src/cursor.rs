use hmac::{Hmac, Mac};
use serde::{Deserialize, Serialize};
use sha2::Sha256;
use thiserror::Error;

use crate::CURSOR_VERSION;

type HmacSha256 = Hmac<Sha256>;

/// Claims bound to a signed replay cursor. A cursor is always scoped to one
/// project and one task and cannot be replayed against another stream.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CursorClaims {
    pub v: u8,
    pub project_id: String,
    pub task_id: String,
    pub seq: i64,
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum CursorError {
    #[error("cursor is malformed")]
    Malformed,
    #[error("cursor signature is invalid")]
    Tampered,
    #[error("cursor version {0} is not supported")]
    UnsupportedVersion(u8),
    #[error("cursor is bound to a different project")]
    CrossProject,
    #[error("cursor is bound to a different task")]
    CrossTask,
    #[error("cursor sequence {cursor_seq} is ahead of the latest available sequence {max_seq}")]
    FutureCursor { cursor_seq: i64, max_seq: i64 },
    #[error("cursor signing key must not be empty")]
    EmptyKey,
}

pub fn encode_cursor(
    secret: &[u8],
    project_id: &str,
    task_id: &str,
    seq: i64,
) -> Result<String, CursorError> {
    if secret.is_empty() {
        return Err(CursorError::EmptyKey);
    }
    let claims = CursorClaims {
        v: CURSOR_VERSION,
        project_id: project_id.to_string(),
        task_id: task_id.to_string(),
        seq,
    };
    let payload = serde_json::to_vec(&claims).map_err(|_| CursorError::Malformed)?;
    let mut mac = HmacSha256::new_from_slice(secret).map_err(|_| CursorError::Malformed)?;
    mac.update(&payload);
    let signature = mac.finalize().into_bytes();
    Ok(format!(
        "v{}.{}.{}",
        CURSOR_VERSION,
        hex_encode(&payload),
        hex_encode(&signature)
    ))
}

pub fn decode_cursor(secret: &[u8], cursor: &str) -> Result<CursorClaims, CursorError> {
    if secret.is_empty() {
        return Err(CursorError::EmptyKey);
    }
    let mut parts = cursor.split('.');
    let prefix = parts.next().ok_or(CursorError::Malformed)?;
    let payload_hex = parts.next().ok_or(CursorError::Malformed)?;
    let signature_hex = parts.next().ok_or(CursorError::Malformed)?;
    if parts.next().is_some() {
        return Err(CursorError::Malformed);
    }
    let version = prefix
        .strip_prefix('v')
        .and_then(|v| v.parse::<u8>().ok())
        .ok_or(CursorError::Malformed)?;
    if version != CURSOR_VERSION {
        return Err(CursorError::UnsupportedVersion(version));
    }
    let payload = hex_decode(payload_hex)?;
    let signature = hex_decode(signature_hex)?;

    let mut mac = HmacSha256::new_from_slice(secret).map_err(|_| CursorError::Malformed)?;
    mac.update(&payload);
    mac.verify_slice(&signature)
        .map_err(|_| CursorError::Tampered)?;

    let claims: CursorClaims =
        serde_json::from_slice(&payload).map_err(|_| CursorError::Malformed)?;
    if claims.v != CURSOR_VERSION {
        return Err(CursorError::UnsupportedVersion(claims.v));
    }
    Ok(claims)
}

pub fn verify_binding(
    claims: &CursorClaims,
    project_id: &str,
    task_id: &str,
) -> Result<(), CursorError> {
    if claims.project_id != project_id {
        return Err(CursorError::CrossProject);
    }
    if claims.task_id != task_id {
        return Err(CursorError::CrossTask);
    }
    Ok(())
}

fn hex_encode(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push(HEX[(byte >> 4) as usize] as char);
        out.push(HEX[(byte & 0x0f) as usize] as char);
    }
    out
}

fn hex_decode(text: &str) -> Result<Vec<u8>, CursorError> {
    if !text.len().is_multiple_of(2) {
        return Err(CursorError::Malformed);
    }
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len() / 2);
    for pair in bytes.as_chunks::<2>().0 {
        let hi = hex_nibble(pair[0])?;
        let lo = hex_nibble(pair[1])?;
        out.push((hi << 4) | lo);
    }
    Ok(out)
}

fn hex_nibble(byte: u8) -> Result<u8, CursorError> {
    match byte {
        b'0'..=b'9' => Ok(byte - b'0'),
        b'a'..=b'f' => Ok(byte - b'a' + 10),
        b'A'..=b'F' => Ok(byte - b'A' + 10),
        _ => Err(CursorError::Malformed),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SECRET: &[u8] = b"fixture-cursor-key-32-bytes-minimum";

    #[test]
    fn round_trip_and_binding() {
        let cursor = encode_cursor(SECRET, "project-a", "task-1", 7).expect("encode");
        let claims = decode_cursor(SECRET, &cursor).expect("decode");
        assert_eq!(claims.seq, 7);
        assert_eq!(claims.project_id, "project-a");
        assert_eq!(claims.task_id, "task-1");
        verify_binding(&claims, "project-a", "task-1").expect("matching binding");
        assert_eq!(
            verify_binding(&claims, "project-b", "task-1"),
            Err(CursorError::CrossProject)
        );
        assert_eq!(
            verify_binding(&claims, "project-a", "task-2"),
            Err(CursorError::CrossTask)
        );
    }

    #[test]
    fn tampered_and_malformed_cursors_are_rejected() {
        let cursor = encode_cursor(SECRET, "project-a", "task-1", 7).expect("encode");
        let mut parts: Vec<String> = cursor.split('.').map(str::to_string).collect();
        let mut payload = hex_decode(&parts[1]).expect("payload hex");
        payload[0] ^= 0x01;
        parts[1] = hex_encode(&payload);
        let tampered = parts.join(".");
        assert_eq!(decode_cursor(SECRET, &tampered), Err(CursorError::Tampered));

        let other_key = decode_cursor(b"different-key", &cursor);
        assert_eq!(other_key, Err(CursorError::Tampered));

        assert_eq!(
            decode_cursor(SECRET, "not-a-cursor"),
            Err(CursorError::Malformed)
        );
        assert_eq!(
            decode_cursor(SECRET, "v2.00.00"),
            Err(CursorError::UnsupportedVersion(2))
        );
    }
}

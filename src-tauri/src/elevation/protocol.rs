use serde::{Deserialize, Serialize};
use serde_json::Value;
use subtle::ConstantTimeEq;

use crate::core::error::{AppError, AppResult};
use crate::core::types::ElevatedCommand;

pub const MAX_FRAME_BYTES: usize = 1024 * 1024; // 1 MiB hard cap

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkerRequest {
    pub token: String,
    pub payload: WorkerPayload,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum WorkerPayload {
    Status,
    Execute { command: ElevatedCommand },
    Shutdown,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkerResponse {
    pub ok: bool,
    pub data: Option<Value>,
    pub error: Option<String>,
    pub pid: u32,
    pub is_elevated: bool,
    pub actions_executed: u64,
}

pub fn generate_random_hex(byte_len: usize) -> AppResult<String> {
    let mut bytes = vec![0u8; byte_len];
    getrandom::getrandom(&mut bytes)
        .map_err(|e| AppError::System(format!("OS 随机数生成失败: {e}")))?;
    let mut hex = String::with_capacity(byte_len * 2);
    for b in bytes {
        use std::fmt::Write;
        let _ = write!(&mut hex, "{b:02x}");
    }
    Ok(hex)
}

pub fn token_matches(provided: &str, expected: &str) -> bool {
    let a = provided.as_bytes();
    let b = expected.as_bytes();
    if a.len() != b.len() || a.is_empty() {
        return false;
    }
    bool::from(a.ct_eq(b))
}

pub fn encode_frame<T: Serialize>(value: &T) -> AppResult<Vec<u8>> {
    let body = serde_json::to_vec(value)?;
    if body.len() > MAX_FRAME_BYTES {
        return Err(AppError::ElevationIpc("消息帧超过 1 MiB 限制".into()));
    }
    let mut frame = Vec::with_capacity(4 + body.len());
    frame.extend_from_slice(&(body.len() as u32).to_le_bytes());
    frame.extend_from_slice(&body);
    Ok(frame)
}

pub fn validate_frame_len(len: u32) -> AppResult<usize> {
    let n = len as usize;
    if n == 0 || n > MAX_FRAME_BYTES {
        return Err(AppError::ElevationIpc(format!("非法消息帧长度: {len}")));
    }
    Ok(n)
}

/// Validates a Windows SID string (`S-1-5-...`) before embedding into SDDL.
pub fn is_valid_sid_string(sid: &str) -> bool {
    if !sid.starts_with("S-1-") || sid.len() < 7 || sid.len() > 128 {
        return false;
    }
    sid[4..]
        .split('-')
        .all(|seg| !seg.is_empty() && seg.bytes().all(|b| b.is_ascii_digit()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn random_token_and_constant_time_compare() {
        let t1 = generate_random_hex(32).unwrap();
        let t2 = generate_random_hex(32).unwrap();
        assert_eq!(t1.len(), 64);
        assert_ne!(t1, t2);
        assert!(token_matches(&t1, &t1));
        assert!(!token_matches(&t1, &t2));
        assert!(!token_matches("", ""));
    }

    #[test]
    fn frame_encode_and_length_bounds() {
        let req = WorkerRequest {
            token: "abc".into(),
            payload: WorkerPayload::Status,
        };
        let bytes = encode_frame(&req).unwrap();
        let len = u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
        assert_eq!(validate_frame_len(len).unwrap(), bytes.len() - 4);
        assert!(validate_frame_len(0).is_err());
        assert!(validate_frame_len((MAX_FRAME_BYTES + 1) as u32).is_err());
    }

    #[test]
    fn sid_validator_rejects_sddl_injection() {
        assert!(is_valid_sid_string("S-1-5-21-3623811015-3361044348-30300820-1013"));
        assert!(!is_valid_sid_string("S-1-5-21)(A;;GA;;;WD)"));
        assert!(!is_valid_sid_string("WD"));
        assert!(!is_valid_sid_string(""));
    }
}

//! 轻量 SHA-256 Proof-of-Work 求解器与验证器（用于反垃圾防刷中继凭证）。

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::constants::{
    DEFAULT_POW_LEADING_ZERO_HEX, MAX_POW_ITERATIONS, MAX_POW_LEADING_ZERO_HEX,
    MIN_POW_LEADING_ZERO_HEX,
};

/// PoW 求解结果。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PowSolution {
    pub challenge: String,
    pub nonce: String,
    pub digest_hex: String,
    pub leading_zero_hex_digits: u32,
    pub attempts: u64,
}

/// 计算 `SHA256("{challenge_prefix}:{nonce}")` 的 64 位小写十六进制摘要。
pub fn compute_pow_digest_hex(challenge_prefix: &str, nonce: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(challenge_prefix.as_bytes());
    hasher.update(b":");
    hasher.update(nonce.as_bytes());
    hex::encode(hasher.finalize())
}

/// 验证给定 `(challenge_prefix, nonce)` 是否满足前导零十六进制位数难度要求。
pub fn verify_pow_nonce(
    challenge_prefix: &str,
    nonce: &str,
    leading_zero_hex_digits: u32,
) -> bool {
    if challenge_prefix.is_empty() || nonce.is_empty() {
        return false;
    }
    let zeros = leading_zero_hex_digits.clamp(MIN_POW_LEADING_ZERO_HEX, MAX_POW_LEADING_ZERO_HEX)
        as usize;
    let digest = compute_pow_digest_hex(challenge_prefix, nonce);
    digest.len() >= zeros && digest.as_bytes()[..zeros].iter().all(|&b| b == b'0')
}

/// 求解轻量 SHA-256 Proof-of-Work Nonce（默认前导 4 位十六进制零，带迭代上限防死循环）。
pub fn solve_pow_challenge(
    challenge_prefix: &str,
    leading_zero_hex_digits: u32,
) -> Option<PowSolution> {
    if challenge_prefix.is_empty() {
        return None;
    }
    let zeros =
        leading_zero_hex_digits.clamp(MIN_POW_LEADING_ZERO_HEX, MAX_POW_LEADING_ZERO_HEX);
    let zeros_usize = zeros as usize;

    for nonce_num in 0..MAX_POW_ITERATIONS {
        let nonce = nonce_num.to_string();
        let digest = compute_pow_digest_hex(challenge_prefix, &nonce);
        if digest.as_bytes()[..zeros_usize]
            .iter()
            .all(|&b| b == b'0')
        {
            return Some(PowSolution {
                challenge: challenge_prefix.to_string(),
                nonce,
                digest_hex: digest,
                leading_zero_hex_digits: zeros,
                attempts: nonce_num + 1,
            });
        }
    }
    None
}

/// 便捷接口：返回求解成功的 Nonce 字符串（默认 4 位前导零）。
pub fn compute_lightweight_pow_nonce(
    challenge_prefix: &str,
    leading_zero_hex_digits: Option<u32>,
) -> Option<String> {
    solve_pow_challenge(
        challenge_prefix,
        leading_zero_hex_digits.unwrap_or(DEFAULT_POW_LEADING_ZERO_HEX),
    )
    .map(|sol| sol.nonce)
}

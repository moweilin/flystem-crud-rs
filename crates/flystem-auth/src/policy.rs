//! 认证强安全策略（密码复杂度、过期、失败锁定与会话有效期）。
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AuthSecurityPolicy {
    pub password_min_len: usize,
    pub require_upper: bool,
    pub require_lower: bool,
    pub require_digit: bool,
    pub require_special: bool,
    pub password_max_age_days: i64,
    pub max_failed_logins: i32,
    pub failed_window_secs: i64,
    pub lockout_secs: i64,
    pub session_ttl_secs: i64,
    pub session_abs_ttl_secs: i64,
}

impl Default for AuthSecurityPolicy {
    fn default() -> Self {
        Self {
            password_min_len: 12,
            require_upper: true,
            require_lower: true,
            require_digit: true,
            require_special: true,
            password_max_age_days: 90,
            max_failed_logins: 5,
            failed_window_secs: 900,
            lockout_secs: 1800,
            session_ttl_secs: 28_800,
            session_abs_ttl_secs: 604_800,
        }
    }
}

impl AuthSecurityPolicy {
    pub fn from_env() -> Self {
        let d = Self::default();
        let u = |k: &str, def: usize| std::env::var(k).ok().and_then(|v| v.parse().ok()).unwrap_or(def);
        let i = |k: &str, def: i64| std::env::var(k).ok().and_then(|v| v.parse().ok()).unwrap_or(def);
        let b = |k: &str, def: bool| {
            std::env::var(k)
                .ok()
                .map(|v| matches!(v.as_str(), "1" | "true" | "TRUE"))
                .unwrap_or(def)
        };
        Self {
            password_min_len: u("FLYSTEM_AUTH_PASSWORD_MIN_LEN", d.password_min_len).max(8),
            require_upper: b("FLYSTEM_AUTH_REQUIRE_UPPER", d.require_upper),
            require_lower: b("FLYSTEM_AUTH_REQUIRE_LOWER", d.require_lower),
            require_digit: b("FLYSTEM_AUTH_REQUIRE_DIGIT", d.require_digit),
            require_special: b("FLYSTEM_AUTH_REQUIRE_SPECIAL", d.require_special),
            password_max_age_days: i("FLYSTEM_AUTH_PASSWORD_MAX_AGE_DAYS", d.password_max_age_days).max(0),
            max_failed_logins: i("FLYSTEM_AUTH_MAX_FAILED_LOGINS", d.max_failed_logins as i64).max(1) as i32,
            failed_window_secs: i("FLYSTEM_AUTH_FAILED_WINDOW_SECS", d.failed_window_secs).max(60),
            lockout_secs: i("FLYSTEM_AUTH_LOCKOUT_SECS", d.lockout_secs).max(60),
            session_ttl_secs: i("FLYSTEM_AUTH_SESSION_TTL_SECS", d.session_ttl_secs).max(300),
            session_abs_ttl_secs: i("FLYSTEM_AUTH_SESSION_ABS_TTL_SECS", d.session_abs_ttl_secs).max(600),
        }
    }
}

/// 校验密码是否满足强安全策略（长度、大小写、数字、特殊字符、不含用户名）。
pub fn validate_password(
    username: &str,
    password: &str,
    policy: &AuthSecurityPolicy,
) -> Result<(), String> {
    if password.chars().count() < policy.password_min_len {
        return Err(format!("密码长度不能少于 {} 位", policy.password_min_len));
    }
    if policy.require_upper && !password.chars().any(|c| c.is_ascii_uppercase()) {
        return Err("密码必须包含至少 1 个大写字母".into());
    }
    if policy.require_lower && !password.chars().any(|c| c.is_ascii_lowercase()) {
        return Err("密码必须包含至少 1 个小写字母".into());
    }
    if policy.require_digit && !password.chars().any(|c| c.is_ascii_digit()) {
        return Err("密码必须包含至少 1 个数字".into());
    }
    if policy.require_special && !password.chars().any(|c| !c.is_ascii_alphanumeric()) {
        return Err("密码必须包含至少 1 个特殊字符".into());
    }
    let uname = username.trim().to_ascii_lowercase();
    if uname.len() >= 3 && password.to_ascii_lowercase().contains(&uname) {
        return Err("密码不能包含用户名".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn password_policy_rejects_weak_and_accepts_strong() {
        let p = AuthSecurityPolicy::default();
        assert!(validate_password("admin", "short", &p).is_err());
        assert!(validate_password("admin", "alllowercase123!", &p).is_err());
        assert!(validate_password("admin", "ALLUPPERCASE123!", &p).is_err());
        assert!(validate_password("admin", "NoDigitsHere!!", &p).is_err());
        assert!(validate_password("admin", "NoSpecialChar123", &p).is_err());
        assert!(validate_password("alice", "Alice#Strong99!", &p).is_err());
        assert!(validate_password("admin", "Adm!n@Secure2026", &p).is_ok());
    }
}

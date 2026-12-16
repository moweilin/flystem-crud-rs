use std::collections::BTreeMap;
use std::sync::OnceLock;
use std::time::Duration;

use aes_gcm::aead::{Aead, KeyInit};
use aes_gcm::{Aes256Gcm, Nonce};
use base64::Engine as _;
use chrono::Utc;
use flystem_seaorm_core::crud::next_version;
use rand::RngCore;
use sea_orm::{
    ActiveModelTrait, ActiveValue::Set, ColumnTrait, ConnectionTrait, EntityTrait, QueryFilter,
    QueryOrder,
};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use uuid::Uuid;

use crate::cache::TtlCache;
use crate::entity::setting;
use crate::service::SystemError;

const ENC_PREFIX: &str = "enc:v1:";
const MASKED_VALUE: &str = "******";

fn public_settings_cache() -> &'static TtlCache<BTreeMap<String, String>> {
    static CACHE: OnceLock<TtlCache<BTreeMap<String, String>>> = OnceLock::new();
    CACHE.get_or_init(|| TtlCache::new(Duration::from_secs(60)))
}

/// 手动清空公开配置内存缓存（`upsert` 已自动触发）。
pub fn invalidate_setting_cache() {
    public_settings_cache().clear();
}

#[derive(Debug, Deserialize)]
pub struct UpsertSettingInput {
    pub group_key: Option<String>,
    pub value: String,
    pub value_type: Option<String>,
    pub description: Option<String>,
    pub is_public: Option<bool>,
    pub is_secret: Option<bool>,
}

fn derive_cipher(raw_key: &str) -> Aes256Gcm {
    let digest = Sha256::digest(raw_key.as_bytes());
    Aes256Gcm::new(&digest)
}

fn encrypt_value(plaintext: &str, raw_key: &str) -> Result<String, SystemError> {
    let cipher = derive_cipher(raw_key);
    let mut nonce_bytes = [0_u8; 12];
    rand::thread_rng().fill_bytes(&mut nonce_bytes);
    let nonce = Nonce::from_slice(&nonce_bytes);
    let ciphertext = cipher
        .encrypt(nonce, plaintext.as_bytes())
        .map_err(|e| SystemError::Crypto(e.to_string()))?;
    let engine = base64::engine::general_purpose::STANDARD;
    Ok(format!(
        "{ENC_PREFIX}{}:{}",
        engine.encode(nonce_bytes),
        engine.encode(ciphertext)
    ))
}

fn decrypt_value(stored: &str, raw_key: Option<&str>) -> Result<String, SystemError> {
    let Some(rest) = stored.strip_prefix(ENC_PREFIX) else {
        return Ok(stored.to_string());
    };
    let Some(key) = raw_key.filter(|k| !k.trim().is_empty()) else {
        return Err(SystemError::Crypto(
            "该配置项已加密，但未配置 FLYSTEM_SETTING_CRYPTO_KEY".into(),
        ));
    };
    let Some((nonce_b64, cipher_b64)) = rest.split_once(':') else {
        return Err(SystemError::Crypto("密文格式非法".into()));
    };
    let engine = base64::engine::general_purpose::STANDARD;
    let nonce_bytes = engine
        .decode(nonce_b64)
        .map_err(|e| SystemError::Crypto(e.to_string()))?;
    let cipher_bytes = engine
        .decode(cipher_b64)
        .map_err(|e| SystemError::Crypto(e.to_string()))?;
    if nonce_bytes.len() != 12 {
        return Err(SystemError::Crypto("nonce 长度非法".into()));
    }
    let cipher = derive_cipher(key);
    let plain = cipher
        .decrypt(Nonce::from_slice(&nonce_bytes), cipher_bytes.as_slice())
        .map_err(|e| SystemError::Crypto(e.to_string()))?;
    String::from_utf8(plain).map_err(|e| SystemError::Crypto(e.to_string()))
}

/// 列表返回（敏感项自动脱敏为 `"******"`）。
pub async fn list_masked<C: ConnectionTrait>(
    db: &C,
    group_key: Option<&str>,
) -> Result<Vec<setting::Model>, SystemError> {
    let mut q = setting::Entity::find()
        .order_by_asc(setting::Column::GroupKey)
        .order_by_asc(setting::Column::Key);
    if let Some(g) = group_key.map(str::trim).filter(|s| !s.is_empty()) {
        q = q.filter(setting::Column::GroupKey.eq(g));
    }
    let rows = q.all(db).await?;
    Ok(rows
        .into_iter()
        .map(|mut m| {
            if m.is_secret {
                m.value = MASKED_VALUE.to_string();
            }
            m
        })
        .collect())
}

/// 获取所有前端公开可读配置（`is_public = true AND is_secret = false`，带 60s 内存缓存）。
pub async fn get_public_map<C: ConnectionTrait>(
    db: &C,
) -> Result<BTreeMap<String, String>, SystemError> {
    if let Some(cached) = public_settings_cache().get("public") {
        return Ok(cached);
    }
    let rows = setting::Entity::find()
        .filter(setting::Column::IsPublic.eq(true))
        .filter(setting::Column::IsSecret.eq(false))
        .all(db)
        .await?;
    let map: BTreeMap<String, String> = rows.into_iter().map(|m| (m.key, m.value)).collect();
    public_settings_cache().insert("public".to_string(), map.clone());
    Ok(map)
}

/// 读取单个配置原始值（若为加密存储且提供了密钥则自动解密）。
pub async fn get_raw<C: ConnectionTrait>(
    db: &C,
    key: &str,
    crypto_key: Option<&str>,
) -> Result<Option<String>, SystemError> {
    let Some(m) = setting::Entity::find()
        .filter(setting::Column::Key.eq(key))
        .one(db)
        .await?
    else {
        return Ok(None);
    };
    Ok(Some(decrypt_value(&m.value, crypto_key)?))
}

/// 幂等新增或更新动态配置（若 `is_secret = true` 且配置了密钥则 AES-256-GCM 加密落库，返回体仍脱敏）。
pub async fn upsert<C: ConnectionTrait>(
    db: &C,
    key: &str,
    input: UpsertSettingInput,
    crypto_key: Option<&str>,
    actor_id: Option<Uuid>,
) -> Result<setting::Model, SystemError> {
    let key = key.trim();
    if key.is_empty() {
        return Err(SystemError::BadRequest("配置键 key 不能为空".into()));
    }
    let now = Utc::now();
    let existing = setting::Entity::find()
        .filter(setting::Column::Key.eq(key))
        .one(db)
        .await?;

    let is_secret = input
        .is_secret
        .unwrap_or_else(|| existing.as_ref().is_some_and(|e| e.is_secret));
    let is_public = if is_secret {
        false
    } else {
        input
            .is_public
            .unwrap_or_else(|| existing.as_ref().is_some_and(|e| e.is_public))
    };

    let stored_value = if is_secret {
        if let Some(ck) = crypto_key.filter(|k| !k.trim().is_empty()) {
            encrypt_value(&input.value, ck)?
        } else {
            input.value
        }
    } else {
        input.value
    };

    let mut saved = if let Some(model) = existing {
        let next_ver = next_version(model.version);
        let mut active: setting::ActiveModel = model.into();
        if let Some(g) = input.group_key {
            active.group_key = Set(g);
        }
        active.value = Set(stored_value);
        if let Some(vt) = input.value_type {
            active.value_type = Set(vt);
        }
        if let Some(desc) = input.description {
            active.description = Set(desc);
        }
        active.is_public = Set(is_public);
        active.is_secret = Set(is_secret);
        active.updated_at = Set(now);
        active.updated_by = Set(actor_id);
        active.version = Set(next_ver);
        active.update(db).await?
    } else {
        let active = setting::ActiveModel {
            id: Set(Uuid::now_v7()),
            group_key: Set(input.group_key.unwrap_or_else(|| "general".to_string())),
            key: Set(key.to_string()),
            value: Set(stored_value),
            value_type: Set(input.value_type.unwrap_or_else(|| "string".to_string())),
            description: Set(input.description.unwrap_or_default()),
            is_public: Set(is_public),
            is_secret: Set(is_secret),
            created_at: Set(now),
            created_by: Set(actor_id),
            updated_at: Set(now),
            updated_by: Set(actor_id),
            version: Set(1),
        };
        active.insert(db).await?
    };

    if saved.is_secret {
        saved.value = MASKED_VALUE.to_string();
    }
    invalidate_setting_cache();
    Ok(saved)
}

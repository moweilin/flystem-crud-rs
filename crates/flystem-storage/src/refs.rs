use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// 文件保留策略。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum RetentionPolicy {
    /// 自动清理：当 `ref_count == 0` 且超过宽限期时由 GC 自动清理
    #[default]
    AutoGc,
    /// 永久保留：即使 `ref_count == 0` 也绝不被 GC 自动清理
    Permanent,
}

impl RetentionPolicy {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::AutoGc => "auto_gc",
            Self::Permanent => "permanent",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "auto_gc" => Some(Self::AutoGc),
            "permanent" => Some(Self::Permanent),
            _ => None,
        }
    }
}

/// 业务引用目标（定位到某条业务记录的某个字段）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileRefTarget {
    pub biz_type: String,
    pub biz_id: String,
    pub field_name: String,
}

impl FileRefTarget {
    pub fn new(
        biz_type: impl Into<String>,
        biz_id: impl Into<String>,
        field_name: impl Into<String>,
    ) -> Self {
        Self {
            biz_type: biz_type.into(),
            biz_id: biz_id.into(),
            field_name: field_name.into(),
        }
    }
}

/// 声明式文件引用属主 trait：由业务实体实现一次，即可配合
/// `StorageService::save_with_refs` / `delete_with_refs` / `sync_owner` / `release_owner`
/// 自动维护 `sys_file_refs` 与 `ref_count`。
pub trait FileRefOwner {
    /// 业务类型常量（如 `"notice"`、`"user"`、`"order"`）
    const BIZ_TYPE: &'static str;
    /// 业务主键字符串
    fn biz_id(&self) -> String;
    /// 返回 `(field_name, file_ids)` 列表，统一覆盖单文件、多文件列表与富文本插图
    fn file_refs(&self) -> Vec<(&'static str, Vec<Uuid>)>;
}

/// 从 Markdown / HTML 正文中提取形如 `/files/<uuid>/download` 或 `/files/<uuid>` 的文件 UUID（去重保序）。
pub fn extract_file_ids(text: &str) -> Vec<Uuid> {
    let mut result = Vec::new();
    let marker = "/files/";
    let mut rest = text;
    while let Some(pos) = rest.find(marker) {
        rest = &rest[pos + marker.len()..];
        let token: String = rest
            .chars()
            .take(36)
            .take_while(|c| c.is_ascii_hexdigit() || *c == '-')
            .collect();
        if let Ok(id) = Uuid::parse_str(&token) {
            if !result.contains(&id) {
                result.push(id);
            }
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_unique_file_ids_from_markdown_and_html() {
        let id1 = Uuid::now_v7();
        let id2 = Uuid::now_v7();
        let body = format!(
            "![a](/api/files/{id1}/download) <img src=\"https://cdn.example.com/api/files/{id2}/download\"> dup /api/files/{id1}/download"
        );
        assert_eq!(extract_file_ids(&body), vec![id1, id2]);
    }
}

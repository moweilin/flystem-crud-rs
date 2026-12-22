//! 统一权限码分段通配匹配内核与双模式透传主体（[`ForwardedPrincipal`]）。
//!
//! 推荐采用 3 段式标准权限码：`<module>:<resource>:<action>`（如 `sys:user:read`、`catalog:book:create`），
//! 同时兼容 2 段式简写。支持以下通配符规则：
//! - `*`：全局通配（匹配任意非空权限码）；
//! - `<module>:*`（如 `sys:*`、`catalog:*`）：模块级通配（匹配该模块下任意层级的权限）；
//! - `<module>:<resource>:*`（如 `sys:user:*`）：资源级通配（匹配该资源的所有操作）；
//! - `<module>:*:<action>`（如 `sys:*:read`、`*:*:read`）：中间段单段通配。

/// 按 `:` 分段判断已授予权限码 `granted` 是否覆盖所需权限码 `required`。
pub fn matches_permission(granted: &str, required: &str) -> bool {
    let g = granted.trim();
    let r = required.trim();
    if g.is_empty() || r.is_empty() {
        return false;
    }
    if g == "*" || g == r {
        return true;
    }

    let g_segs: Vec<&str> = g.split(':').collect();
    let r_segs: Vec<&str> = r.split(':').collect();

    if g_segs.last() == Some(&"*") {
        let prefix = &g_segs[..g_segs.len() - 1];
        // 末尾 `*` 至少匹配 1 个分段（防 `sys:*` 匹配 `sys` 或 `book:*` 误匹配 `bookmark:read`）
        if r_segs.len() <= prefix.len() {
            return false;
        }
        return prefix
            .iter()
            .zip(r_segs.iter())
            .all(|(gs, rs)| *gs == "*" || gs == rs);
    }

    if g_segs.len() != r_segs.len() {
        return false;
    }
    g_segs
        .iter()
        .zip(r_segs.iter())
        .all(|(gs, rs)| *gs == "*" || gs == rs)
}

/// 判断主体（管理员标记 / 角色集合 / 权限集合）是否具备指定权限码。
pub fn has_permission(
    is_admin: bool,
    roles: &[String],
    permissions: &[String],
    required: &str,
) -> bool {
    if is_admin || roles.iter().any(|r| r == "admin") {
        return true;
    }
    permissions
        .iter()
        .any(|granted| matches_permission(granted, required))
}

/// 判断主体是否具备 `required_any` 中的任意一个权限码（OR）。
pub fn has_any_permission(
    is_admin: bool,
    roles: &[String],
    permissions: &[String],
    required_any: &[&str],
) -> bool {
    if required_any.is_empty() {
        return true;
    }
    if is_admin || roles.iter().any(|r| r == "admin") {
        return true;
    }
    required_any
        .iter()
        .any(|req| permissions.iter().any(|g| matches_permission(g, req)))
}

/// 判断主体是否同时具备 `required_all` 中的全部权限码（AND）。
pub fn has_all_permissions(
    is_admin: bool,
    roles: &[String],
    permissions: &[String],
    required_all: &[&str],
) -> bool {
    if is_admin || roles.iter().any(|r| r == "admin") {
        return true;
    }
    required_all
        .iter()
        .all(|req| permissions.iter().any(|g| matches_permission(g, req)))
}

/// 从权限码提取默认分组名（首段，如 `"sys:user:read"` → `"sys"`）。
pub fn permission_group(code: &str) -> &str {
    code.trim()
        .split(':')
        .next()
        .filter(|s| !s.is_empty())
        .unwrap_or("default")
}

/// 跨边界透传给 `axum::http::Request::extensions()` 的已认证主体上下文（供 Java FFI / 网关模式与独立 Axum 共用同一套提取器）。
#[derive(Debug, Clone, Default)]
pub struct ForwardedPrincipal {
    pub auth_required: bool,
    pub user_id: Option<String>,
    pub username: Option<String>,
    pub tenant_id: Option<String>,
    pub is_admin: bool,
    pub roles: Vec<String>,
    pub permissions: Vec<String>,
}

impl ForwardedPrincipal {
    pub fn is_authenticated(&self) -> bool {
        self.user_id.as_deref().is_some_and(|s| !s.trim().is_empty())
            || self
                .username
                .as_deref()
                .is_some_and(|s| !s.trim().is_empty())
    }

    pub fn is_admin(&self) -> bool {
        self.is_admin
            || self.roles.iter().any(|r| r == "admin")
            || self.permissions.iter().any(|p| p == "*")
    }

    pub fn has_permission(&self, required: &str) -> bool {
        if !self.auth_required {
            return true;
        }
        if !self.is_authenticated() {
            return false;
        }
        has_permission(self.is_admin, &self.roles, &self.permissions, required)
    }

    pub fn has_any_permission(&self, required_any: &[&str]) -> bool {
        if !self.auth_required {
            return true;
        }
        if !self.is_authenticated() {
            return false;
        }
        has_any_permission(self.is_admin, &self.roles, &self.permissions, required_any)
    }

    pub fn has_all_permissions(&self, required_all: &[&str]) -> bool {
        if !self.auth_required {
            return true;
        }
        if !self.is_authenticated() {
            return false;
        }
        has_all_permissions(self.is_admin, &self.roles, &self.permissions, required_all)
    }

    #[cfg(feature = "crud")]
    pub fn user_id_as_uuid(&self) -> Option<::uuid::Uuid> {
        self.user_id
            .as_deref()
            .and_then(|s| ::uuid::Uuid::parse_str(s.trim()).ok())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn segment_wildcard_matching_works_consistently() {
        // 全局通配
        assert!(matches_permission("*", "sys:user:read"));
        assert!(matches_permission("*", "book:read"));
        assert!(!matches_permission("*", ""));

        // 精确匹配
        assert!(matches_permission("sys:user:read", "sys:user:read"));
        assert!(!matches_permission("sys:user:read", "sys:user:create"));

        // 模块级 & 资源级末尾通配
        assert!(matches_permission("sys:*", "sys:user:read"));
        assert!(matches_permission("sys:*", "sys:role:create"));
        assert!(matches_permission("sys:user:*", "sys:user:read"));
        assert!(matches_permission("sys:user:*", "sys:user:delete"));
        assert!(matches_permission("catalog:book:*", "catalog:book:update"));

        // 防前缀误匹配
        assert!(!matches_permission("catalog:book:*", "catalog:bookmark:read"));
        assert!(!matches_permission("sys:user:*", "sys:user"));
        assert!(!matches_permission("sys:*", "system:user:read"));

        // 中间段单段通配
        assert!(matches_permission("sys:*:read", "sys:user:read"));
        assert!(matches_permission("sys:*:read", "sys:dict:read"));
        assert!(!matches_permission("sys:*:read", "sys:user:create"));
        assert!(!matches_permission("sys:*:read", "catalog:book:read"));
        assert!(matches_permission("*:*:read", "catalog:book:read"));
        assert!(!matches_permission("*:*:read", "catalog:book:delete"));
    }

    #[test]
    fn any_and_all_permission_checks() {
        let roles = vec!["editor".to_string()];
        let perms = vec!["catalog:book:*".to_string(), "sys:*:read".to_string()];

        assert!(has_any_permission(
            false,
            &roles,
            &perms,
            &["trade:order:approve", "catalog:book:create"]
        ));
        assert!(!has_any_permission(
            false,
            &roles,
            &perms,
            &["trade:order:approve", "sys:user:create"]
        ));
        assert!(has_all_permissions(
            false,
            &roles,
            &perms,
            &["catalog:book:delete", "sys:dict:read"]
        ));
        assert!(!has_all_permissions(
            false,
            &roles,
            &perms,
            &["catalog:book:delete", "sys:dict:create"]
        ));
        // admin 始终放行
        assert!(has_all_permissions(
            true,
            &[],
            &[],
            &["trade:order:approve", "sys:user:delete"]
        ));
    }
}

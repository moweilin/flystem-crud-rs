//! 启用能力 trait：标记含 `enabled`（bool，默认 true）的实体。
//! 查询侧可据此统一过滤 `enabled = true`；启用状态判定走 [`Enabled::is_enabled`]。
//! 各实体的实现见各自实体文件（entity/user.rs、entity/role.rs、entity/group.rs）。

/// 实现「是否启用」的实体：含 `enabled` 布尔字段（true=启用，false=停用）。
pub trait Enabled {
    /// 是否启用
    fn is_enabled(&self) -> bool;
}

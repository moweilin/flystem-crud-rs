//! 软删除能力 trait：标记含 `deleted_at`（Unix 秒，0=未删除）的实体。
//! 查询侧可据此统一过滤 `deleted_at = 0`；删除状态判定走 [`SoftDelete::is_deleted`]。
//! 各实体的实现见各自实体文件（entity/user.rs、entity/role.rs、entity/group.rs）。

/// 实现软删除的实体：含 `deleted_at` 数字时间戳（0=未删除，非 0=已软删时刻）。
pub trait SoftDelete {
    /// 软删除时间戳（Unix 秒；0=未删除）
    fn deleted_at(&self) -> i64;

    /// 是否已软删除（`deleted_at != 0`）
    fn is_deleted(&self) -> bool {
        self.deleted_at() != 0
    }
}

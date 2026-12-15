//! 层级（单继承）能力 trait：标记含 `parent_id` 的实体（父级 ID 类型泛型）。
//! 沿 parent 链可递归继承祖先权限/层级；根判定走 [`Hierarchy::is_root`]（`parent_id == ROOT` 哨兵）。
//! 各实体的实现见各自实体文件（entity/role.rs、entity/group.rs）。

/// 具有单继承父级链的实体。
/// `Id` 为父级 ID 类型；`ROOT` 为「无父级」哨兵值（如 `Uuid::nil()`、`0`、`""`）。
pub trait Hierarchy {
    /// 父级 ID 类型
    type Id: PartialEq;
    /// 「根 / 无父级」哨兵值
    const ROOT: Self::Id;

    /// 父级 ID（单继承）
    fn parent_id(&self) -> Self::Id;

    /// 是否根（`parent_id == ROOT`，不继承其他节点）
    fn is_root(&self) -> bool {
        self.parent_id() == Self::ROOT
    }
}

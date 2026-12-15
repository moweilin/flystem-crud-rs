//! 显示名能力 trait：标记具有人类可读显示名的实体（语言中立；内容当前为中文）。
//! user/role/group 均以 `display_name` 字段承载（role/group 的 `name` 为英文/代码标识）。
//! 各实体的实现见各自实体文件（entity/user.rs、entity/role.rs、entity/group.rs）。

/// 具有显示名的实体：统一取人类可读展示名。
pub trait DisplayName {
    /// 显示名
    fn display_name(&self) -> &str;
}

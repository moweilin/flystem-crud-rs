use chrono::Utc;
use flystem_auth::entity::permission;
use sea_orm::{ActiveModelTrait, ActiveValue::Set, ConnectionTrait, DbErr, EntityTrait};

/// 后台通用模块内置权限点注册表。
pub const BUILTIN_PERMISSIONS: &[(&str, &str, &str, &str, i32)] = &[
    ("sys:file:read", "查看文件", "查看文件列表与下载私有文件", "文件存储", 10),
    ("sys:file:upload", "上传文件", "上传文件到对象存储", "文件存储", 11),
    ("sys:file:delete", "管理/删除文件", "修改文件保留策略、删除与触发 GC", "文件存储", 12),
    ("sys:dict:read", "查看字典", "查看数据字典类型与字典项", "数据字典", 20),
    ("sys:dict:write", "维护字典", "新增/修改/删除字典类型与字典项", "数据字典", 21),
    ("sys:setting:read", "查看系统配置", "查看系统参数列表（敏感值脱敏）", "系统配置", 30),
    ("sys:setting:write", "修改系统配置", "新增/修改系统动态参数", "系统配置", 31),
    ("sys:audit:read", "查看审计日志", "检索与查看系统操作审计日志", "审计日志", 40),
    ("sys:menu:read", "查看菜单", "查看系统菜单定义", "菜单管理", 50),
    ("sys:menu:write", "维护菜单", "新增/修改/删除菜单与权限绑定", "菜单管理", 51),
    ("sys:notice:read", "查看公告", "查看公告管理列表", "站内公告", 60),
    ("sys:notice:write", "维护公告", "发布/编辑/归档/删除站内公告", "站内公告", 61),
];

/// 幂等写入内置后台权限点元数据到 `sys_permissions`（兼容 PostgreSQL / SQLite / MySQL）。
pub async fn seed_builtin_permissions<C: ConnectionTrait>(db: &C) -> Result<(), DbErr> {
    let now = Utc::now();
    for &(code, name, desc, grp, sort) in BUILTIN_PERMISSIONS {
        if let Some(existing) = permission::Entity::find_by_id(code.to_string()).one(db).await? {
            let mut active: permission::ActiveModel = existing.into();
            active.name = Set(name.to_string());
            active.description = Set(desc.to_string());
            active.grp = Set(grp.to_string());
            active.sort = Set(sort);
            active.updated_at = Set(now);
            active.update(db).await?;
        } else {
            let active = permission::ActiveModel {
                code: Set(code.to_string()),
                name: Set(name.to_string()),
                description: Set(desc.to_string()),
                grp: Set(grp.to_string()),
                sort: Set(sort),
                created_at: Set(now),
                updated_at: Set(now),
            };
            active.insert(db).await?;
        }
    }
    Ok(())
}

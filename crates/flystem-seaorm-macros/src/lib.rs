//! 通用 SeaORM 实体辅助宏（与 `flystem-seaorm-core` 配对）。
//!
//! - `#[entity_base]`：标注在普通 Rust `struct` 上定义用户自定义抽象基类。
//!   **注意**：展开后会消费该 `struct`（编译后不存在同名的具体 `struct`，不可直接实例化），
//!   并在类型命名空间生成：
//!   1. **同名 `trait MyBase`**（含各字段 `fn <field>(&self) -> &T` getter 与 `fn set_<field>(&mut self, value: T)` setter）；
//!   2. **配套 `trait MyBaseActive`**（面向 SeaORM `ActiveModel`，含 `fn set_<field>(&mut self, value: T)`，内部赋值 `ActiveValue::Set(value)`）；
//!   在宏命名空间生成同名编译期字段注入规则，语义等价于 Java 的 `abstract class`：
//!   业务函数可直接以 `fn f<T: MyBase>(e: &mut T)`、`fn f(e: &mut dyn MyBase)` 或 `fn f<A: MyBaseActive>(a: &mut A)` 操作所有继承该基类的实体。
//! - `#[entity(...)]`：统一组合宏，自动完成基类字段注入 + 自定义基类同名 `trait` 自动 `impl` +
//!   `#[sea_orm(table_name)]` 前缀改写 + `#[sea_orm::model]` 展开。
//!   - `extends(...)` 支持内置基类（`BaseEntity`、`LinkEntity`、`TimestampedEntity`、`AppendEntity`）、
//!     原子能力（`CreatedAt`、`CreatedBy`、`UpdatedAt`、`UpdatedBy`、`Versioned`）以及任意 `#[entity_base]` 自定义基类路径。
//!   - 省略 `extends(...)` 时默认 `extends(BaseEntity)`；传 `extends()` 不注入基类字段。
//!   - `prefix_env = "ENV_KEY"`：编译期读取环境变量为 `table_name` 添加前缀。
//! - `#[table_prefix(env = "ENV_KEY")]`：独立表名前缀属性宏（按需单独使用）。

use proc_macro::TokenStream;
use quote::{format_ident, quote};
use syn::{
    parse::{Parse, ParseStream, Parser},
    parse_macro_input,
    punctuated::Punctuated,
    Expr, ExprLit, Field, Fields, Ident, ItemStruct, Lit, LitStr, Meta, Path, Token, Visibility,
};

#[cfg(all(feature = "user-id-i64", feature = "user-id-string"))]
compile_error!("features `user-id-i64` and `user-id-string` are mutually exclusive");

#[cfg(all(feature = "tenant-id-i64", feature = "tenant-id-string"))]
compile_error!("features `tenant-id-i64` and `tenant-id-string` are mutually exclusive");

fn user_id_tokens() -> proc_macro2::TokenStream {
    #[cfg(feature = "user-id-i64")]
    {
        quote! { i64 }
    }
    #[cfg(feature = "user-id-string")]
    {
        quote! { String }
    }
    #[cfg(not(any(feature = "user-id-i64", feature = "user-id-string")))]
    {
        quote! { Uuid }
    }
}

fn tenant_id_tokens() -> proc_macro2::TokenStream {
    #[cfg(feature = "tenant-id-i64")]
    {
        quote! { i64 }
    }
    #[cfg(feature = "tenant-id-string")]
    {
        quote! { String }
    }
    #[cfg(not(any(feature = "tenant-id-i64", feature = "tenant-id-string")))]
    {
        quote! { Uuid }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum BaseField {
    CreatedAt,
    CreatedBy,
    UpdatedAt,
    UpdatedBy,
    Version,
    TenantId,
}

impl BaseField {
    const BASE_ENTITY: [Self; 5] = [
        Self::CreatedAt,
        Self::CreatedBy,
        Self::UpdatedAt,
        Self::UpdatedBy,
        Self::Version,
    ];
    const LINK_ENTITY: [Self; 2] = [Self::CreatedAt, Self::CreatedBy];
    const TIMESTAMPED_ENTITY: [Self; 2] = [Self::CreatedAt, Self::UpdatedAt];
    const APPEND_ENTITY: [Self; 1] = [Self::CreatedAt];
    const TENANT_ENTITY: [Self; 1] = [Self::TenantId];

    fn field_def(self, with_schema_attr: bool) -> Field {
        let dt_schema = if with_schema_attr {
            quote! { #[schema(value_type = String, format = DateTime)] }
        } else {
            quote! {}
        };
        let audit_ty = user_id_tokens();
        let tenant_ty = tenant_id_tokens();
        match self {
            Self::CreatedAt => syn::parse_quote! {
                #[doc = "创建时间"]
                #[sea_orm(default_expr = "Expr::current_timestamp()")]
                #dt_schema
                pub created_at: DateTimeUtc
            },
            Self::CreatedBy => {
                syn::parse_quote! { #[doc = "创建人（users.id；系统/引导可空）"] pub created_by: Option<#audit_ty> }
            }
            Self::UpdatedAt => syn::parse_quote! {
                #[doc = "更新时间"]
                #[sea_orm(default_expr = "Expr::current_timestamp()")]
                #dt_schema
                pub updated_at: DateTimeUtc
            },
            Self::UpdatedBy => {
                syn::parse_quote! { #[doc = "更新人（users.id；可空）"] pub updated_by: Option<#audit_ty> }
            }
            Self::Version => syn::parse_quote! {
                #[doc = "乐观锁版本号"]
                #[sea_orm(default_value = 1)]
                pub version: i32
            },
            Self::TenantId => {
                syn::parse_quote! { #[doc = "租户 ID（多租户隔离）"] pub tenant_id: Option<#tenant_ty> }
            }
        }
    }

    fn trait_impl(self, ident: &Ident) -> proc_macro2::TokenStream {
        let audit_ty = user_id_tokens();
        let tenant_ty = tenant_id_tokens();
        match self {
            Self::CreatedAt => quote! {
                impl ::flystem_seaorm_core::CreatedAt for #ident {
                    type Time = DateTimeUtc;
                    fn created_at(&self) -> Self::Time { self.created_at }
                }
            },
            Self::CreatedBy => quote! {
                impl ::flystem_seaorm_core::CreatedBy for #ident {
                    type Id = #audit_ty;
                    fn created_by(&self) -> Option<Self::Id> { self.created_by.clone() }
                }
            },
            Self::UpdatedAt => quote! {
                impl ::flystem_seaorm_core::UpdatedAt for #ident {
                    type Time = DateTimeUtc;
                    fn updated_at(&self) -> Self::Time { self.updated_at }
                }
            },
            Self::UpdatedBy => quote! {
                impl ::flystem_seaorm_core::UpdatedBy for #ident {
                    type Id = #audit_ty;
                    fn updated_by(&self) -> Option<Self::Id> { self.updated_by.clone() }
                }
            },
            Self::Version => quote! {
                impl ::flystem_seaorm_core::Versioned for #ident {
                    fn version(&self) -> i32 { self.version }
                }
            },
            Self::TenantId => quote! {
                impl ::flystem_seaorm_core::TenantScoped for #ident {
                    type Id = #tenant_ty;
                    fn tenant_id(&self) -> Option<Self::Id> { self.tenant_id.clone() }
                }
            },
        }
    }
}

fn push_unique(target: &mut Vec<BaseField>, fields: &[BaseField]) {
    for &f in fields {
        if !target.contains(&f) {
            target.push(f);
        }
    }
}

fn resolve_builtin_base(path: &Path) -> Option<&'static [BaseField]> {
    if path.segments.len() != 1 {
        return None;
    }
    let name = path.segments[0].ident.to_string();
    match name.as_str() {
        "BaseEntity" => Some(&BaseField::BASE_ENTITY),
        "LinkEntity" => Some(&BaseField::LINK_ENTITY),
        "TimestampedEntity" => Some(&BaseField::TIMESTAMPED_ENTITY),
        "AppendEntity" => Some(&BaseField::APPEND_ENTITY),
        "TenantEntity" | "TenantScoped" => Some(&BaseField::TENANT_ENTITY),
        "CreatedAt" => Some(&[BaseField::CreatedAt]),
        "CreatedBy" => Some(&[BaseField::CreatedBy]),
        "UpdatedAt" => Some(&[BaseField::UpdatedAt]),
        "UpdatedBy" => Some(&[BaseField::UpdatedBy]),
        "Versioned" => Some(&[BaseField::Version]),
        _ => None,
    }
}

struct EntityArgs {
    builtin_fields: Vec<BaseField>,
    custom_bases: Vec<Path>,
    prefix_env: Option<LitStr>,
}

fn parse_entity_args(attr: TokenStream) -> syn::Result<EntityArgs> {
    let mut builtin_fields = Vec::new();
    let mut custom_bases = Vec::new();
    let mut prefix_env = None;
    let mut has_extends = false;

    if !attr.is_empty() {
        let metas = Punctuated::<Meta, Token![,]>::parse_terminated.parse(attr)?;
        for meta in metas {
            match meta {
                Meta::List(list) if list.path.is_ident("extends") => {
                    has_extends = true;
                    if !list.tokens.is_empty() {
                        let paths = list
                            .parse_args_with(Punctuated::<Path, Token![,]>::parse_terminated)?;
                        for path in paths {
                            if let Some(fields) = resolve_builtin_base(&path) {
                                push_unique(&mut builtin_fields, fields);
                            } else {
                                custom_bases.push(path);
                            }
                        }
                    }
                }
                Meta::NameValue(nv) if nv.path.is_ident("prefix_env") => {
                    if let Expr::Lit(ExprLit {
                        lit: Lit::Str(s), ..
                    }) = &nv.value
                    {
                        prefix_env = Some(s.clone());
                    } else {
                        return Err(syn::Error::new_spanned(
                            &nv.value,
                            "prefix_env 需要字符串字面量，如 prefix_env = \"FLYSTEM_SYS_TABLE_PREFIX\"",
                        ));
                    }
                }
                other => {
                    return Err(syn::Error::new_spanned(
                        &other,
                        "entity 仅支持 extends(...) 与 prefix_env = \"...\"",
                    ));
                }
            }
        }
    }

    if !has_extends {
        push_unique(&mut builtin_fields, &BaseField::BASE_ENTITY);
    }

    Ok(EntityArgs {
        builtin_fields,
        custom_bases,
        prefix_env,
    })
}

fn apply_table_prefix(item_struct: &mut ItemStruct, env_key: &str) {
    let prefix = std::env::var(env_key).unwrap_or_default();
    for attr in item_struct.attrs.iter_mut() {
        if !attr.path().is_ident("sea_orm") {
            continue;
        }
        let Meta::List(list) = &attr.meta else {
            continue;
        };
        let Ok(mut metas) =
            Punctuated::<Meta, Token![,]>::parse_terminated.parse2(list.tokens.clone())
        else {
            continue;
        };
        let mut changed = false;
        for m in metas.iter_mut() {
            if let Meta::NameValue(nv) = m {
                if nv.path.is_ident("table_name") {
                    if let Expr::Lit(ExprLit {
                        lit: Lit::Str(s), ..
                    }) = &nv.value
                    {
                        let full = LitStr::new(&format!("{prefix}{}", s.value()), s.span());
                        nv.value = Expr::Lit(ExprLit {
                            attrs: Vec::new(),
                            lit: Lit::Str(full),
                        });
                        changed = true;
                    }
                }
            }
        }
        if changed {
            *attr = syn::parse_quote! { #[sea_orm(#metas)] };
        }
    }
}

fn active_trait_path(path: &Path) -> Path {
    let mut p = path.clone();
    if let Some(last) = p.segments.last_mut() {
        last.ident = format_ident!("{}Active", last.ident);
    }
    p
}

/// 统一实体组合宏：注入 `extends(...)` 指定的内置/自定义基类字段、改写 `prefix_env` 表前缀，并自动展开 `#[sea_orm::model]`。
#[proc_macro_attribute]
pub fn entity(attr: TokenStream, item: TokenStream) -> TokenStream {
    let args = match parse_entity_args(attr) {
        Ok(v) => v,
        Err(e) => return e.to_compile_error().into(),
    };

    let mut s = parse_macro_input!(item as ItemStruct);
    // 剥离供 flystem-codegen 扫描用的 #[flystem_crud(...)] 标记属性，避免 rustc 报未知属性错误
    s.attrs.retain(|a| !a.path().is_ident("flystem_crud"));
    if let Fields::Named(ref mut named_fields) = s.fields {
        for field in named_fields.named.iter_mut() {
            field.attrs.retain(|a| !a.path().is_ident("flystem_crud"));
        }
    }
    if let Some(env_key) = &args.prefix_env {
        apply_table_prefix(&mut s, &env_key.value());
    }

    let with_schema_attr = s
        .attrs
        .iter()
        .any(|a| a.path().is_ident("derive") && quote!(#a).to_string().contains("ToSchema"));

    let Fields::Named(named) = &mut s.fields else {
        return syn::Error::new_spanned(&s, "entity 仅适用于带命名字段的结构体")
            .to_compile_error()
            .into();
    };

    if with_schema_attr {
        for field in named.named.iter_mut() {
            let is_rel = matches!(
                &field.ty,
                syn::Type::Path(tp)
                    if tp
                        .path
                        .segments
                        .last()
                        .is_some_and(|seg| matches!(
                            seg.ident.to_string().as_str(),
                            "BelongsTo" | "HasOne" | "HasMany"
                        ))
            );
            if is_rel && !field.attrs.iter().any(|a| a.path().is_ident("schema")) {
                field.attrs.push(syn::parse_quote!(#[schema(ignore)]));
            }
        }
    }

    named
        .named
        .extend(args.builtin_fields.iter().map(|f| f.field_def(with_schema_attr)));

    let ident = &s.ident;
    let mut impls: Vec<proc_macro2::TokenStream> = args
        .builtin_fields
        .iter()
        .map(|f| f.trait_impl(ident))
        .collect();

    let has_all_base = BaseField::BASE_ENTITY
        .iter()
        .all(|f| args.builtin_fields.contains(f));
    let audit_ty = user_id_tokens();
    if has_all_base {
        impls.push(quote! {
            impl ::flystem_seaorm_core::BaseEntityActive for ActiveModel {
                type Time = DateTimeUtc;
                type Id = #audit_ty;
                fn stamp_create(&mut self, now: Self::Time, actor: Option<Self::Id>) {
                    self.created_at = ::sea_orm::ActiveValue::Set(now);
                    self.created_by = ::sea_orm::ActiveValue::Set(actor.clone());
                    self.updated_at = ::sea_orm::ActiveValue::Set(now);
                    self.updated_by = ::sea_orm::ActiveValue::Set(actor);
                    self.version = ::sea_orm::ActiveValue::Set(1);
                }
                fn stamp_update(
                    &mut self,
                    now: Self::Time,
                    actor: Option<Self::Id>,
                    current_version: i32,
                ) {
                    self.updated_at = ::sea_orm::ActiveValue::Set(now);
                    self.updated_by = ::sea_orm::ActiveValue::Set(actor);
                    self.version = ::sea_orm::ActiveValue::Set(current_version.saturating_add(1));
                }
            }
        });
    } else if args.builtin_fields.contains(&BaseField::CreatedAt)
        && args.builtin_fields.contains(&BaseField::CreatedBy)
    {
        impls.push(quote! {
            impl ::flystem_seaorm_core::LinkEntityActive for ActiveModel {
                type Time = DateTimeUtc;
                type Id = #audit_ty;
                fn stamp_link(&mut self, now: Self::Time, actor: Option<Self::Id>) {
                    self.created_at = ::sea_orm::ActiveValue::Set(now);
                    self.created_by = ::sea_orm::ActiveValue::Set(actor);
                }
            }
        });
    }

    if let Some((first, rest)) = args.custom_bases.split_first() {
        let active_first = active_trait_path(first);
        quote! {
            #first! {
                self_path = #first;
                active_path = #active_first;
                next = [#(#rest),*];
                #s
            }
            #(#impls)*
        }
        .into()
    } else {
        quote! {
            #[::sea_orm::model]
            #s
            #(#impls)*
        }
        .into()
    }
}

/// 标注在普通 Rust `struct` 上定义用户自定义抽象基类，供 `#[entity(extends(MyBase))]` 零缩进继承。
///
/// 展开说明（类比 Java `abstract class`）：
/// - 原 `struct` 仅作为字段声明模板，展开后**不再存在同名具体 `struct`**（不能直接构造实例）；
/// - 自动生成同名 `trait MyBase`（含 `fn <field>(&self) -> &<Type>` getter 与 `fn set_<field>(&mut self, value: <Type>)` setter）；
/// - 自动生成配套 `trait MyBaseActive`（面向 `ActiveModel`，含 `fn set_<field>(&mut self, value: <Type>)`）；
/// - 当实体通过 `#[entity(extends(MyBase))]` 继承时，自动注入全部字段并生成 `impl MyBase for Model` 与 `impl MyBaseActive for ActiveModel`。
#[proc_macro_attribute]
pub fn entity_base(_attr: TokenStream, item: TokenStream) -> TokenStream {
    let s = parse_macro_input!(item as ItemStruct);
    let Fields::Named(named) = &s.fields else {
        return syn::Error::new_spanned(&s, "entity_base 仅适用于带命名字段的结构体")
            .to_compile_error()
            .into();
    };

    let ident = &s.ident;
    let active_ident = format_ident!("{ident}Active");
    let vis = &s.vis;
    let doc_attrs: Vec<_> = s
        .attrs
        .iter()
        .filter(|a| a.path().is_ident("doc"))
        .collect();
    let fields: Vec<&Field> = named.named.iter().collect();

    let model_trait_methods: Vec<_> = fields
        .iter()
        .filter_map(|f| {
            let fname = f.ident.as_ref()?;
            let setter = format_ident!("set_{fname}");
            let fty = &f.ty;
            Some(quote! {
                fn #fname(&self) -> &#fty;
                fn #setter(&mut self, value: #fty);
            })
        })
        .collect();
    let model_impl_methods: Vec<_> = fields
        .iter()
        .filter_map(|f| {
            let fname = f.ident.as_ref()?;
            let setter = format_ident!("set_{fname}");
            let fty = &f.ty;
            Some(quote! {
                fn #fname(&self) -> &#fty { &self.#fname }
                fn #setter(&mut self, value: #fty) { self.#fname = value; }
            })
        })
        .collect();

    let active_trait_methods: Vec<_> = fields
        .iter()
        .filter_map(|f| {
            let fname = f.ident.as_ref()?;
            let setter = format_ident!("set_{fname}");
            let fty = &f.ty;
            Some(quote! {
                fn #setter(&mut self, value: #fty);
            })
        })
        .collect();
    let active_impl_methods: Vec<_> = fields
        .iter()
        .filter_map(|f| {
            let fname = f.ident.as_ref()?;
            let setter = format_ident!("set_{fname}");
            let fty = &f.ty;
            Some(quote! {
                fn #setter(&mut self, value: #fty) {
                    self.#fname = ::sea_orm::ActiveValue::Set(value);
                }
            })
        })
        .collect();

    let trait_defs = quote! {
        #(#doc_attrs)*
        #vis trait #ident {
            #(#model_trait_methods)*
        }

        #[doc = "配套 `ActiveModel` 局部赋值 trait（由 `#[entity_base]` 自动生成）。"]
        #vis trait #active_ident {
            #(#active_trait_methods)*
        }
    };

    let macro_body = quote! {
        (
            self_path = $self_path:path;
            active_path = $active_path:path;
            next = [$($next:path),*];
            $(#[$meta:meta])*
            $svis:vis struct $sname:ident {
                $(
                    $(#[$fmeta:meta])*
                    $fvis:vis $fname:ident : $fty:ty
                ),* $(,)?
            }
        ) => {
            ::flystem_seaorm_macros::__entity_chain! {
                next = [$($next),*];
                $(#[$meta])*
                $svis struct $sname {
                    $(
                        $(#[$fmeta])*
                        $fvis $fname : $fty,
                    )*
                    #(#fields,)*
                }
            }
            impl $self_path for $sname {
                #(#model_impl_methods)*
            }
            impl $active_path for ActiveModel {
                #(#active_impl_methods)*
            }
        };
    };

    if matches!(vis, Visibility::Inherited) {
        quote! {
            #trait_defs
            #[allow(unused_macros)]
            macro_rules! #ident {
                #macro_body
            }
        }
        .into()
    } else if matches!(vis, Visibility::Public(_)) {
        quote! {
            #trait_defs
            #[macro_export]
            #[allow(unused_macros, non_snake_case)]
            macro_rules! #ident {
                #macro_body
            }
        }
        .into()
    } else {
        let internal = format_ident!("__flystem_entity_base_{ident}");
        quote! {
            #trait_defs
            #[allow(unused_macros, non_snake_case)]
            macro_rules! #internal {
                #macro_body
            }
            #[allow(unused_imports)]
            #vis use #internal as #ident;
        }
        .into()
    }
}

struct ChainInput {
    next: Vec<Path>,
    item: ItemStruct,
}

impl Parse for ChainInput {
    fn parse(input: ParseStream) -> syn::Result<Self> {
        let kw: Ident = input.parse()?;
        if kw != "next" {
            return Err(syn::Error::new_spanned(kw, "expected `next`"));
        }
        let _: Token![=] = input.parse()?;
        let content;
        syn::bracketed!(content in input);
        let next = Punctuated::<Path, Token![,]>::parse_terminated(&content)?
            .into_iter()
            .collect();
        let _: Token![;] = input.parse()?;
        let item: ItemStruct = input.parse()?;
        Ok(Self { next, item })
    }
}

/// 内部宏：驱动多自定义基类链式展开，末尾附加 `#[sea_orm::model]`。
#[doc(hidden)]
#[proc_macro]
pub fn __entity_chain(input: TokenStream) -> TokenStream {
    let ChainInput { next, item } = parse_macro_input!(input as ChainInput);
    if let Some((first, rest)) = next.split_first() {
        let active_first = active_trait_path(first);
        quote! {
            #first! {
                self_path = #first;
                active_path = #active_first;
                next = [#(#rest),*];
                #item
            }
        }
        .into()
    } else {
        quote! {
            #[::sea_orm::model]
            #item
        }
        .into()
    }
}

/// 独立表名前缀属性宏：就地为 `#[sea_orm(table_name)]` 加前缀。
#[proc_macro_attribute]
pub fn table_prefix(attr: TokenStream, item: TokenStream) -> TokenStream {
    let args = parse_macro_input!(attr with Punctuated::<Meta, Token![,]>::parse_terminated);
    let mut env: Option<LitStr> = None;
    for meta in &args {
        if let Meta::NameValue(nv) = meta {
            if nv.path.is_ident("env") {
                if let Expr::Lit(ExprLit {
                    lit: Lit::Str(s), ..
                }) = &nv.value
                {
                    env = Some(s.clone());
                }
            }
        }
    }
    let Some(env) = env else {
        return syn::Error::new(
            proc_macro2::Span::call_site(),
            "table_prefix 需要 env = \"...\"",
        )
        .to_compile_error()
        .into();
    };

    let mut item_struct = parse_macro_input!(item as ItemStruct);
    apply_table_prefix(&mut item_struct, &env.value());
    quote! { #item_struct }.into()
}

/// 零运行时开销的自定义 FFI Service 方法标注宏：
/// 标注在 `pub async fn <name>(db: &DatabaseConnection, req: <ReqDto>[, actor_id: Option<UserId>]) -> Result<<RespDto>, CrudError>` 上，
/// 供 `flystem-codegen` 静态扫描并自动生成 Rust `crud/ffi.rs` 派发分支与 Java 强类型 `*Client` 方法及 DTO `record`。
///
/// 支持属性：`entity = "book"`（必填）、`action = "batch_tx"`（可选，默认函数名）、`perm = "demo:book:write"`（可选）。
#[proc_macro_attribute]
pub fn flystem_ffi(_attr: TokenStream, item: TokenStream) -> TokenStream {
    item
}

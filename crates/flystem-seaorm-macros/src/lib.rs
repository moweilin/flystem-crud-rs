//! 通用 SeaORM 实体辅助宏（与 `flystem-seaorm-core` 配对）。
//!
//! - `#[entity_base]`：标注在普通 Rust `struct` 上定义用户自定义基类，支持跨模块路径引用。
//! - `#[entity(...)]`：统一组合宏，自动完成基类字段注入 + `#[sea_orm(table_name)]` 前缀改写 + `#[sea_orm::model]` 展开。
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

#[derive(Clone, Copy, PartialEq, Eq)]
enum BaseField {
    CreatedAt,
    CreatedBy,
    UpdatedAt,
    UpdatedBy,
    Version,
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

    fn field_def(self) -> Field {
        match self {
            Self::CreatedAt => syn::parse_quote! {
                #[doc = "创建时间"]
                #[sea_orm(default_expr = "Expr::current_timestamp()")]
                pub created_at: DateTimeUtc
            },
            Self::CreatedBy => {
                syn::parse_quote! { #[doc = "创建人（users.id；系统/引导可空）"] pub created_by: Option<Uuid> }
            }
            Self::UpdatedAt => syn::parse_quote! {
                #[doc = "更新时间"]
                #[sea_orm(default_expr = "Expr::current_timestamp()")]
                pub updated_at: DateTimeUtc
            },
            Self::UpdatedBy => {
                syn::parse_quote! { #[doc = "更新人（users.id；可空）"] pub updated_by: Option<Uuid> }
            }
            Self::Version => syn::parse_quote! {
                #[doc = "乐观锁版本号"]
                #[sea_orm(default_value = 1)]
                pub version: i32
            },
        }
    }

    fn trait_impl(self, ident: &Ident) -> proc_macro2::TokenStream {
        match self {
            Self::CreatedAt => quote! {
                impl ::flystem_seaorm_core::CreatedAt for #ident {
                    type Time = DateTimeUtc;
                    fn created_at(&self) -> Self::Time { self.created_at }
                }
            },
            Self::CreatedBy => quote! {
                impl ::flystem_seaorm_core::CreatedBy for #ident {
                    type Id = Uuid;
                    fn created_by(&self) -> Option<Self::Id> { self.created_by }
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
                    type Id = Uuid;
                    fn updated_by(&self) -> Option<Self::Id> { self.updated_by }
                }
            },
            Self::Version => quote! {
                impl ::flystem_seaorm_core::Versioned for #ident {
                    fn version(&self) -> i32 { self.version }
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

/// 统一实体组合宏：注入 `extends(...)` 指定的内置/自定义基类字段、改写 `prefix_env` 表前缀，并自动展开 `#[sea_orm::model]`。
#[proc_macro_attribute]
pub fn entity(attr: TokenStream, item: TokenStream) -> TokenStream {
    let args = match parse_entity_args(attr) {
        Ok(v) => v,
        Err(e) => return e.to_compile_error().into(),
    };

    let mut s = parse_macro_input!(item as ItemStruct);
    if let Some(env_key) = &args.prefix_env {
        apply_table_prefix(&mut s, &env_key.value());
    }

    let Fields::Named(named) = &mut s.fields else {
        return syn::Error::new_spanned(&s, "entity 仅适用于带命名字段的结构体")
            .to_compile_error()
            .into();
    };

    named
        .named
        .extend(args.builtin_fields.iter().map(|f| f.field_def()));

    let ident = &s.ident;
    let impls = args.builtin_fields.iter().map(|f| f.trait_impl(ident));

    if let Some((first, rest)) = args.custom_bases.split_first() {
        quote! {
            #first! {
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

/// 标注在普通 Rust `struct` 上定义用户自定义基类，供 `#[entity(extends(MyBase))]` 零缩进继承。
#[proc_macro_attribute]
pub fn entity_base(_attr: TokenStream, item: TokenStream) -> TokenStream {
    let s = parse_macro_input!(item as ItemStruct);
    let Fields::Named(named) = &s.fields else {
        return syn::Error::new_spanned(&s, "entity_base 仅适用于带命名字段的结构体")
            .to_compile_error()
            .into();
    };

    let ident = &s.ident;
    let vis = &s.vis;
    let fields: Vec<&Field> = named.named.iter().collect();

    if matches!(vis, Visibility::Inherited) {
        quote! {
            #[allow(unused_macros)]
            macro_rules! #ident {
                (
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
                };
            }
        }
        .into()
    } else if matches!(vis, Visibility::Public(_)) {
        quote! {
            #[macro_export]
            #[allow(unused_macros, non_snake_case)]
            macro_rules! #ident {
                (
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
                };
            }
        }
        .into()
    } else {
        let internal = format_ident!("__flystem_entity_base_{ident}");
        quote! {
            #[allow(unused_macros, non_snake_case)]
            macro_rules! #internal {
                (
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
                };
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
        quote! {
            #first! {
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

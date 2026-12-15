//! 通用 SeaORM 辅助宏（proc-macro crate；与 `seaorm-core` 配对，trait 定义在 seaorm-core）。
//!
//! - `#[base_model]` / `#[base_model(skip(field1, ...))]`：向 Model 注入基础字段
//!   `created_at / created_by / updated_at / updated_by / version`（可通过 `skip(...)` 禁用任意子集；
//!   `created_at`/`updated_at` 带 `Expr::current_timestamp()` 默认值，`version` 默认值 `1`），
//!   并分别为注入的字段实现 `seaorm_core::{CreatedAt, CreatedBy, UpdatedAt, UpdatedBy, Versioned}`
//!   （5 字段全存在时自动满足 `seaorm_core::BaseModel`）。
//!   配合 SeaORM 2 `#[sea_orm::model]` 紧凑语法时，宏叠加顺序须为：
//!   `#[base_model(...)]` → `#[table_prefix(...)]` → `#[sea_orm::model]` → `#[derive(..., DeriveEntityModel, ...)]` → `#[sea_orm(table_name = "...")]`，
//!   使字段与表名前缀在 `#[sea_orm::model]` 拆分为 `Model` + `ModelEx` 前生效。
//! - `#[table_prefix(env = "ENV_KEY")]`：就地把结构体上 `#[sea_orm(table_name = "base")]` 的表名改写为
//!   「前缀 + base」（前缀于宏展开时 `std::env::var(env)` 读取）；无 sea_orm/table_name 则忽略。
//!
//! 因 SeaORM 无结构体继承、且 derive 的 `table_name` 只收字面量，故用属性宏分别实现「字段注入 + trait 实现」
//! 与「表名前缀」。

use proc_macro::TokenStream;
use quote::quote;
use syn::{
    parse::Parser, parse_macro_input, punctuated::Punctuated, Expr, ExprLit, Field, Fields,
    Ident, ItemStruct, Lit, LitStr, Meta, Token,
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
    const ALL: [Self; 5] = [
        Self::CreatedAt,
        Self::CreatedBy,
        Self::UpdatedAt,
        Self::UpdatedBy,
        Self::Version,
    ];

    fn from_name(name: &str) -> Option<Self> {
        match name {
            "created_at" => Some(Self::CreatedAt),
            "created_by" => Some(Self::CreatedBy),
            "updated_at" => Some(Self::UpdatedAt),
            "updated_by" => Some(Self::UpdatedBy),
            "version" => Some(Self::Version),
            _ => None,
        }
    }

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

fn parse_skipped_fields(attr: TokenStream) -> syn::Result<Vec<BaseField>> {
    let mut skipped = Vec::new();
    if attr.is_empty() {
        return Ok(skipped);
    }
    let args = Punctuated::<Meta, Token![,]>::parse_terminated.parse(attr)?;
    for meta in args {
        let Meta::List(list) = &meta else {
            return Err(syn::Error::new_spanned(
                &meta,
                "base_model 仅支持 skip(created_at, created_by, updated_at, updated_by, version)",
            ));
        };
        if !list.path.is_ident("skip") {
            return Err(syn::Error::new_spanned(
                &list.path,
                "base_model 未知参数，仅支持 skip(...)",
            ));
        }
        let idents = list.parse_args_with(Punctuated::<Ident, Token![,]>::parse_terminated)?;
        for ident in idents {
            let name = ident.to_string();
            let Some(field) = BaseField::from_name(&name) else {
                return Err(syn::Error::new_spanned(
                    &ident,
                    format!(
                        "未知基础字段 `{name}`，可选：created_at, created_by, updated_at, updated_by, version"
                    ),
                ));
            };
            if skipped.contains(&field) {
                return Err(syn::Error::new_spanned(
                    &ident,
                    format!("重复跳过基础字段 `{name}`"),
                ));
            }
            skipped.push(field);
        }
    }
    Ok(skipped)
}

/// 向 Model 注入基础字段并按注入字段实现 `seaorm_core` 能力 trait。
/// 置于 `#[derive(DeriveEntityModel)]` 之上；支持 `#[base_model(skip(field1, ...))]` 禁用指定字段。
#[proc_macro_attribute]
pub fn base_model(attr: TokenStream, item: TokenStream) -> TokenStream {
    let skipped = match parse_skipped_fields(attr) {
        Ok(v) => v,
        Err(e) => return e.to_compile_error().into(),
    };

    let mut s = parse_macro_input!(item as ItemStruct);
    let Fields::Named(named) = &mut s.fields else {
        return syn::Error::new_spanned(&s, "base_model 仅适用于带命名字段的结构体")
            .to_compile_error()
            .into();
    };

    let active: Vec<BaseField> = BaseField::ALL
        .into_iter()
        .filter(|f| !skipped.contains(f))
        .collect();

    named.named.extend(active.iter().map(|f| f.field_def()));

    let ident = &s.ident;
    let impls = active.iter().map(|f| f.trait_impl(ident));
    let expanded = quote! {
        #s
        #(#impls)*
    };
    expanded.into()
}

/// 就地为 `#[sea_orm(table_name)]` 加前缀；仅消费 `env`，无 sea_orm/table_name 时忽略。
#[proc_macro_attribute]
pub fn table_prefix(attr: TokenStream, item: TokenStream) -> TokenStream {
    let args = parse_macro_input!(attr with Punctuated::<Meta, Token![,]>::parse_terminated);
    let mut env: Option<LitStr> = None;
    for meta in &args {
        if let Meta::NameValue(nv) = meta {
            if nv.path.is_ident("env") {
                if let Expr::Lit(ExprLit { lit: Lit::Str(s), .. }) = &nv.value {
                    env = Some(s.clone());
                }
            }
        }
    }
    let env = match env {
        Some(e) => e,
        None => {
            return syn::Error::new(proc_macro2::Span::call_site(), "table_prefix 需要 env = \"...\"")
                .to_compile_error()
                .into()
        }
    };
    let prefix = std::env::var(env.value()).unwrap_or_default();

    let mut item_struct = parse_macro_input!(item as ItemStruct);
    for attr in item_struct.attrs.iter_mut() {
        if !attr.path().is_ident("sea_orm") {
            continue;
        }
        let Meta::List(list) = &attr.meta else { continue };
        let Ok(mut metas) =
            Punctuated::<Meta, Token![,]>::parse_terminated.parse2(list.tokens.clone())
        else {
            continue;
        };
        let mut changed = false;
        for m in metas.iter_mut() {
            if let Meta::NameValue(nv) = m {
                if nv.path.is_ident("table_name") {
                    if let Expr::Lit(ExprLit { lit: Lit::Str(s), .. }) = &nv.value {
                        let full = LitStr::new(&format!("{prefix}{}", s.value()), s.span());
                        nv.value = Expr::Lit(ExprLit { attrs: Vec::new(), lit: Lit::Str(full) });
                        changed = true;
                    }
                }
            }
        }
        if changed {
            *attr = syn::parse_quote! { #[sea_orm(#metas)] };
        }
    }

    quote! { #item_struct }.into()
}

//! 基于 `utoipa` 的 OpenAPI 3.1 + Swagger UI 基础设施（零编译期联网下载，离线/内网构建安全）。
//!
//! 启用 `flystem-axum` 的 `openapi` feature 后可用，配合 `flystem-codegen --openapi`
//! 一键挂载 Swagger UI（默认 `/api/_docs` 与 `/api/_openapi.json`），也支持合并业务手写 `OpenApi`。

use std::sync::Arc;

use axum::response::Html;
use axum::routing::get;
use axum::{Json, Router};
use utoipa::openapi::security::{HttpAuthScheme, HttpBuilder, SecurityScheme};
use utoipa::Modify;

pub use utoipa;

const DEFAULT_SWAGGER_CDN: &str = "https://unpkg.com/swagger-ui-dist@5";
const QUERY_BUILDER_ASSET: &str = include_str!("../assets/query_builder.html");

/// 自动向 OpenAPI 文档注册 `bearer_auth`（HTTP Bearer）安全方案。
pub struct BearerSecurityAddon;

impl Modify for BearerSecurityAddon {
    fn modify(&self, openapi: &mut utoipa::openapi::OpenApi) {
        let components = openapi.components.get_or_insert_with(Default::default);
        components.add_security_scheme(
            "bearer_auth",
            SecurityScheme::Http(
                HttpBuilder::new()
                    .scheme(HttpAuthScheme::Bearer)
                    .bearer_format("Token")
                    .build(),
            ),
        );
    }
}

/// 为 `OpenApi` 文档中的所有路径统一加上指定前缀（如 `"/api/sys"`）。
pub fn prefix_paths(mut doc: utoipa::openapi::OpenApi, prefix: &str) -> utoipa::openapi::OpenApi {
    let p = prefix.trim().trim_matches('/');
    if p.is_empty() {
        return doc;
    }
    let old_paths = std::mem::take(&mut doc.paths.paths);
    for (path, item) in old_paths {
        let s = path.trim().trim_matches('/');
        let full = if s.is_empty() {
            format!("/{p}")
        } else {
            format!("/{p}/{s}")
        };
        doc.paths.paths.insert(full, item);
    }
    doc
}

/// Swagger UI 与内置静态登录页的联动配置。
#[derive(Debug, Clone)]
pub struct SwaggerLoginConfig {
    /// 登录页路径（如 `"/login"`）
    pub login_page_path: String,
    /// 认证 API 前缀（如 `"/api/auth"`）
    pub auth_api_base: String,
}

/// Swagger UI 挂载扩展选项（登录联动 + `_meta` 可视化查询构建抽屉）。
#[derive(Debug, Clone, Default)]
pub struct SwaggerUiOptions {
    pub login: Option<SwaggerLoginConfig>,
    /// 可选：聚合 `_meta` 接口地址（如 `"/api/_meta"`）；非空时在 Swagger UI 中内置可视化查询构建抽屉
    pub meta_url: Option<String>,
}

/// 将任意 `utoipa::openapi::OpenApi` 文档挂载为 Axum OpenAPI JSON + Swagger UI 路由。
///
/// 可通过环境变量 `FLYSTEM_SWAGGER_UI_CDN` 覆盖前端资源地址（如内网静态目录 `/swagger-ui`）。
pub fn swagger_router<S>(
    docs_path: &str,
    openapi_json_path: &str,
    doc: utoipa::openapi::OpenApi,
) -> Router<S>
where
    S: Clone + Send + Sync + 'static,
{
    swagger_router_with_options(docs_path, openapi_json_path, doc, SwaggerUiOptions::default())
}

/// 挂载 Swagger UI 与 OpenAPI JSON，并可选联动内置静态登录页（顶部登录状态栏 + 一键跳转 `?redirect=` + 自动预授权）。
pub fn swagger_router_with_login<S>(
    docs_path: &str,
    openapi_json_path: &str,
    doc: utoipa::openapi::OpenApi,
    login_cfg: Option<SwaggerLoginConfig>,
) -> Router<S>
where
    S: Clone + Send + Sync + 'static,
{
    swagger_router_with_options(
        docs_path,
        openapi_json_path,
        doc,
        SwaggerUiOptions {
            login: login_cfg,
            meta_url: None,
        },
    )
}

/// 挂载 Swagger UI 与 OpenAPI JSON，完整支持登录状态栏联动与 `_meta` 可视化查询构建抽屉。
pub fn swagger_router_with_options<S>(
    docs_path: &str,
    openapi_json_path: &str,
    doc: utoipa::openapi::OpenApi,
    options: SwaggerUiOptions,
) -> Router<S>
where
    S: Clone + Send + Sync + 'static,
{
    let page_title = {
        let t = doc.info.title.trim();
        if t.is_empty() {
            "API — Swagger UI".to_string()
        } else {
            format!("{t} — Swagger UI")
        }
    };
    let doc_arc = Arc::new(doc);
    let cdn = std::env::var("FLYSTEM_SWAGGER_UI_CDN")
        .ok()
        .map(|s| s.trim_end_matches('/').to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| DEFAULT_SWAGGER_CDN.to_string());

    let html = Arc::new(render_swagger_html(
        openapi_json_path,
        &cdn,
        &page_title,
        options.login.as_ref(),
        options.meta_url.as_deref(),
    ));

    Router::new()
        .route(
            openapi_json_path,
            get({
                let doc = doc_arc.clone();
                move || {
                    let doc = doc.clone();
                    async move { Json((*doc).clone()) }
                }
            }),
        )
        .route(
            docs_path,
            get({
                let html = html.clone();
                move || {
                    let html = html.clone();
                    async move { Html((*html).clone()) }
                }
            }),
        )
}

fn render_swagger_html(
    openapi_json_path: &str,
    cdn: &str,
    page_title: &str,
    login_cfg: Option<&SwaggerLoginConfig>,
    meta_url: Option<&str>,
) -> String {
    let escaped_page_title = page_title
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;");
    let query_builder_html = meta_url
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|url| QUERY_BUILDER_ASSET.replace("__FLYSTEM_META_URL__", &url.replace('"', "")))
        .unwrap_or_default();
    let (auth_bar_html, auth_bar_script) = match login_cfg {
        Some(cfg) => {
            let login_path = cfg.login_page_path.trim().replace('"', "");
            let auth_base = cfg
                .auth_api_base
                .trim()
                .trim_end_matches('/')
                .replace('"', "");
            let bar = r##"<div id="flystem-auth-bar" style="position:fixed;bottom:20px;right:20px;z-index:9999;display:inline-flex;align-items:center;gap:8px;padding:5px 8px 5px 12px;border-radius:999px;background:rgba(15,23,42,0.88);backdrop-filter:blur(10px);border:1px solid rgba(148,163,184,0.28);box-shadow:0 6px 20px rgba(0,0,0,0.22);color:#f8fafc;font-family:-apple-system,BlinkMacSystemFont,'Segoe UI',Roboto,'PingFang SC',sans-serif;font-size:12px;line-height:1;">
    <span id="flystem-auth-user" style="position:relative;display:inline-flex;align-items:center;gap:7px;">
      <span id="flystem-auth-dot" style="width:7px;height:7px;border-radius:50%;background:#94a3b8;flex-shrink:0;"></span>
      <span id="flystem-auth-status" style="color:#cbd5e1;max-width:140px;overflow:hidden;text-overflow:ellipsis;white-space:nowrap;">检测中...</span>
      <div id="flystem-auth-popover" class="flystem-auth-popover" style="display:none;"></div>
    </span>
    <a id="flystem-login-link" href="#" target="_blank" rel="opener" style="padding:5px 12px;border-radius:999px;background:#3b82f6;color:#fff;text-decoration:none;font-weight:600;transition:background 0.15s;white-space:nowrap;">登录</a>
    <button id="flystem-logout-btn" type="button" style="display:none;padding:5px 10px;border-radius:999px;border:1px solid rgba(239,68,68,0.45);background:rgba(239,68,68,0.18);color:#fecaca;cursor:pointer;font-size:12px;line-height:1;white-space:nowrap;">退出</button>
  </div>"##
                .to_string();
            let script = format!(
                r##"
      (function initFlystemAuthBar() {{
        const loginPath = "{login_path}";
        const authBase = "{auth_base}";
        const tokenKey = "flystem_auth_token";
        const barEl = document.getElementById("flystem-auth-bar");
        const userWrap = document.getElementById("flystem-auth-user");
        const popoverEl = document.getElementById("flystem-auth-popover");
        const dotEl = document.getElementById("flystem-auth-dot");
        const statusEl = document.getElementById("flystem-auth-status");
        const loginLink = document.getElementById("flystem-login-link");
        const logoutBtn = document.getElementById("flystem-logout-btn");
        const redirectTarget = encodeURIComponent(window.location.pathname + window.location.search);
        const loginUrl = loginPath + "?popup=1&redirect=" + redirectTarget;
        loginLink.href = loginUrl;
        loginLink.addEventListener("click", (e) => {{
          e.preventDefault();
          window.open(loginUrl, "_blank");
        }});

        let currentAuthInfo = null;
        let hideTimer = null;
        function showPopover() {{
          if (!currentAuthInfo) return;
          if (hideTimer) {{ clearTimeout(hideTimer); hideTimer = null; }}
          popoverEl.style.display = "block";
        }}
        function scheduleHidePopover() {{
          hideTimer = setTimeout(() => {{ popoverEl.style.display = "none"; }}, 140);
        }}
        userWrap.addEventListener("mouseenter", showPopover);
        userWrap.addEventListener("mouseleave", scheduleHidePopover);
        popoverEl.addEventListener("mouseenter", showPopover);
        popoverEl.addEventListener("mouseleave", scheduleHidePopover);

        function escHtml(s) {{
          return String(s).replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;").replace(/"/g, "&quot;");
        }}
        function renderPopover(me) {{
          if (!me) {{
            popoverEl.innerHTML = "";
            popoverEl.style.display = "none";
            userWrap.style.cursor = "default";
            return;
          }}
          const roles = Array.isArray(me.roles) ? me.roles : [];
          const perms = Array.isArray(me.permissions) ? me.permissions : [];
          const roleHtml = roles.length
            ? roles.map(r => '<span class="flystem-pop-tag flystem-pop-role">' + escHtml(r) + '</span>').join("")
            : '<span class="flystem-pop-empty">无</span>';
          const permHtml = perms.length
            ? perms.map(p => '<span class="flystem-pop-tag flystem-pop-perm">' + escHtml(p) + '</span>').join("")
            : '<span class="flystem-pop-empty">无</span>';
          popoverEl.innerHTML =
            '<div class="flystem-pop-sec"><div class="flystem-pop-label">角色</div><div class="flystem-pop-list">' + roleHtml + '</div></div>' +
            '<div class="flystem-pop-sec"><div class="flystem-pop-label">权限 (' + perms.length + ')</div><div class="flystem-pop-list flystem-pop-scroll">' + permHtml + '</div></div>';
          userWrap.style.cursor = "pointer";
        }}

        function mountIntoTopbar() {{
          const topbar = document.querySelector("#swagger-ui .topbar .topbar-wrapper");
          if (!topbar || !barEl) return false;
          if (!topbar.contains(barEl)) {{
            barEl.style.position = "static";
            barEl.style.bottom = "";
            barEl.style.right = "";
            barEl.style.zIndex = "";
            barEl.style.marginLeft = "12px";
            barEl.style.flexShrink = "0";
            barEl.style.background = "rgba(255,255,255,0.08)";
            barEl.style.border = "1px solid rgba(255,255,255,0.16)";
            barEl.style.boxShadow = "none";
            topbar.appendChild(barEl);
          }}
          return true;
        }}

        const swaggerRoot = document.getElementById("swagger-ui");
        if (swaggerRoot && typeof MutationObserver !== "undefined") {{
          let topbarScheduled = false;
          const obs = new MutationObserver(() => {{
            if (topbarScheduled) return;
            topbarScheduled = true;
            requestAnimationFrame(() => {{
              topbarScheduled = false;
              mountIntoTopbar();
            }});
          }});
          obs.observe(swaggerRoot, {{ childList: true, subtree: true }});
        }}
        mountIntoTopbar();

        function getTok() {{
          try {{ return localStorage.getItem(tokenKey) || ""; }} catch (_) {{ return ""; }}
        }}
        function clearTok() {{
          try {{ localStorage.removeItem(tokenKey); }} catch (_) {{}}
        }}
        function headers() {{
          const h = {{}};
          const t = getTok();
          if (t) h["Authorization"] = "Bearer " + t;
          return h;
        }}
        let verifiedLoggedIn = null;
        function syncSwaggerAuth(loggedIn) {{
          try {{
            if (loggedIn) {{
              const tok = getTok();
              if (tok && ui && ui.preauthorizeApiKey) {{
                ui.preauthorizeApiKey("bearer_auth", tok);
              }}
            }} else if (ui && ui.authActions && ui.authActions.logout) {{
              ui.authActions.logout(["bearer_auth"]);
            }}
          }} catch (_) {{}}
        }}
        window.__flystemSyncSwaggerAuth = () => {{
          if (verifiedLoggedIn !== null) syncSwaggerAuth(verifiedLoggedIn);
        }};

        function refreshAuthStatus() {{
          fetch(authBase + "/me", {{ credentials: "same-origin", headers: headers() }})
            .then(res => {{
              if (res.ok) return res.json();
              if (res.status === 401 || res.status === 403) clearTok();
              return null;
            }})
            .then(raw => {{
              const me = (raw && typeof raw === "object" && "code" in raw && "data" in raw) ? raw.data : raw;
              if (me && (me.user || me.username)) {{
                const u = me.user || me;
                verifiedLoggedIn = true;
                currentAuthInfo = {{
                  roles: Array.isArray(me.roles) ? me.roles : [],
                  permissions: Array.isArray(me.permissions) ? me.permissions : []
                }};
                window.__flystemCurrentAuth = currentAuthInfo;
                dotEl.style.background = "#22c55e";
                statusEl.style.color = "#f8fafc";
                statusEl.textContent = u.display_name || u.username;
                loginLink.style.display = "none";
                logoutBtn.style.display = "inline-block";
                renderPopover(currentAuthInfo);
                syncSwaggerAuth(true);
              }} else {{
                verifiedLoggedIn = false;
                currentAuthInfo = null;
                window.__flystemCurrentAuth = null;
                dotEl.style.background = "#f59e0b";
                statusEl.style.color = "#cbd5e1";
                statusEl.textContent = "未登录";
                loginLink.style.display = "inline-block";
                logoutBtn.style.display = "none";
                renderPopover(null);
                syncSwaggerAuth(false);
              }}
              if (typeof window.__flystemDecorateOpPerms === "function") {{
                window.__flystemDecorateOpPerms();
              }}
              if (typeof window.__flystemRefreshQueryMeta === "function") {{
                window.__flystemRefreshQueryMeta();
              }}
            }})
            .catch(() => {{
              verifiedLoggedIn = false;
              currentAuthInfo = null;
              window.__flystemCurrentAuth = null;
              dotEl.style.background = "#f59e0b";
              statusEl.style.color = "#cbd5e1";
              statusEl.textContent = "未登录";
              loginLink.style.display = "inline-block";
              logoutBtn.style.display = "none";
              renderPopover(null);
              syncSwaggerAuth(false);
              if (typeof window.__flystemDecorateOpPerms === "function") {{
                window.__flystemDecorateOpPerms();
              }}
              if (typeof window.__flystemRefreshQueryMeta === "function") {{
                window.__flystemRefreshQueryMeta();
              }}
            }});
        }}

        window.addEventListener("message", (e) => {{
          if (e.origin === window.location.origin && e.data && e.data.type === "flystem-auth-changed") {{
            refreshAuthStatus();
          }}
        }});
        if (typeof BroadcastChannel !== "undefined") {{
          try {{
            const bc = new BroadcastChannel("flystem_auth");
            bc.onmessage = (e) => {{
              if (e.data && e.data.type === "flystem-auth-changed") {{
                refreshAuthStatus();
              }}
            }};
          }} catch (_) {{}}
        }}
        window.addEventListener("storage", (e) => {{
          if (e.key === tokenKey) refreshAuthStatus();
        }});

        refreshAuthStatus();

        logoutBtn.addEventListener("click", () => {{
          fetch(authBase + "/logout", {{ method: "POST", credentials: "same-origin", headers: headers() }})
            .finally(() => {{
              clearTok();
              if (typeof BroadcastChannel !== "undefined") {{
                try {{ new BroadcastChannel("flystem_auth").postMessage({{ type: "flystem-auth-changed" }}); }} catch (_) {{}}
              }}
              refreshAuthStatus();
            }});
        }});
      }})();"##
            );
            (bar, script)
        }
        None => (String::new(), String::new()),
    };

    format!(
        r##"<!DOCTYPE html>
<html lang="zh-CN">
<head>
  <meta charset="utf-8" />
  <meta name="viewport" content="width=device-width, initial-scale=1" />
  <title>{escaped_page_title}</title>
  <link rel="stylesheet" href="{cdn}/swagger-ui.css" />
  <style>
    body {{ margin: 0; background: #fafafa; }}
    #swagger-ui .topbar .download-url-wrapper {{ min-width: 0; }}
    .flystem-auth-popover {{
      position: absolute;
      top: calc(100% + 10px);
      right: -20px;
      width: 280px;
      padding: 12px 14px;
      border-radius: 12px;
      background: rgba(15, 23, 42, 0.96);
      backdrop-filter: blur(12px);
      border: 1px solid rgba(148, 163, 184, 0.28);
      box-shadow: 0 14px 36px rgba(0, 0, 0, 0.42);
      color: #f8fafc;
      z-index: 10000;
      text-align: left;
      line-height: 1.4;
    }}
    .flystem-pop-sec + .flystem-pop-sec {{ margin-top: 10px; padding-top: 10px; border-top: 1px solid rgba(148, 163, 184, 0.18); }}
    .flystem-pop-label {{ font-size: 11px; color: #94a3b8; margin-bottom: 6px; font-weight: 600; }}
    .flystem-pop-list {{ display: flex; flex-wrap: wrap; gap: 5px; }}
    .flystem-pop-scroll {{ max-height: 180px; overflow-y: auto; }}
    .flystem-pop-tag {{ display: inline-block; padding: 2px 7px; border-radius: 6px; font-size: 11px; font-family: ui-monospace, SFMono-Regular, Menlo, Consolas, monospace; }}
    .flystem-pop-role {{ background: rgba(59, 130, 246, 0.22); border: 1px solid rgba(59, 130, 246, 0.45); color: #bfdbfe; }}
    .flystem-pop-perm {{ background: rgba(34, 197, 94, 0.15); border: 1px solid rgba(34, 197, 94, 0.35); color: #bbf7d0; }}
    .flystem-pop-empty {{ font-size: 11px; color: #64748b; }}
    .flystem-op-perm {{
      display: inline-flex;
      align-items: center;
      gap: 4px;
      margin: 0 8px 0 auto;
      padding: 2px 8px;
      border-radius: 999px;
      font-size: 11px;
      font-weight: 600;
      font-family: ui-monospace, SFMono-Regular, Menlo, Consolas, monospace;
      white-space: nowrap;
      flex-shrink: 0;
      border: 1px solid rgba(100, 116, 139, 0.35);
      background: rgba(100, 116, 139, 0.1);
      color: #475569;
    }}
    .flystem-op-perm.granted {{
      border-color: rgba(34, 197, 94, 0.45);
      background: rgba(34, 197, 94, 0.12);
      color: #15803d;
    }}
    .flystem-op-perm.denied {{
      border-color: rgba(239, 68, 68, 0.45);
      background: rgba(239, 68, 68, 0.1);
      color: #b91c1c;
    }}
  </style>
</head>
<body>
  {auth_bar_html}
  <div id="swagger-ui"></div>
  <script src="{cdn}/swagger-ui-bundle.js" crossorigin></script>
  <script src="{cdn}/swagger-ui-standalone-preset.js" crossorigin></script>
  <script>
    window.onload = function() {{
      const ui = SwaggerUIBundle({{
        url: "{openapi_json_path}",
        dom_id: "#swagger-ui",
        deepLinking: true,
        presets: [SwaggerUIBundle.presets.apis, SwaggerUIStandalonePreset],
        layout: "StandaloneLayout",
        requestInterceptor: function(req) {{
          req.credentials = "same-origin";
          return req;
        }},
        onComplete: function() {{
          try {{
            if (typeof window.__flystemSyncSwaggerAuth === "function") {{
              window.__flystemSyncSwaggerAuth();
              return;
            }}
            const tok = localStorage.getItem("flystem_auth_token");
            if (tok && ui.preauthorizeApiKey) {{
              ui.preauthorizeApiKey("bearer_auth", tok);
            }}
          }} catch (_) {{}}
        }}
      }});
      window.ui = ui;
      (function initFlystemOpPermBadges() {{
        const opPermMap = new Map();

        function matchesPermission(granted, required) {{
          const g = (granted || "").trim();
          const r = (required || "").trim();
          if (!g || !r) return false;
          if (g === "*" || g === r) return true;
          const gs = g.split(":");
          const rs = r.split(":");
          if (gs[gs.length - 1] === "*") {{
            const prefix = gs.slice(0, -1);
            if (rs.length <= prefix.length) return false;
            return prefix.every((seg, i) => seg === "*" || seg === rs[i]);
          }}
          if (gs.length !== rs.length) return false;
          return gs.every((seg, i) => seg === "*" || seg === rs[i]);
        }}

        function evalPermSpec(spec, auth) {{
          if (!auth) return null;
          const roles = auth.roles || [];
          const perms = auth.permissions || [];
          if (roles.includes("admin") || perms.includes("*")) return true;
          const has = code => perms.some(g => matchesPermission(g, code));
          if (spec.mode === "any") return spec.codes.some(has);
          if (spec.mode === "all") return spec.codes.every(has);
          return spec.codes.every(has);
        }}

        function parsePermFromDesc(desc) {{
          if (!desc || typeof desc !== "string") return null;
          const m = desc.match(/所需权限(?:（(任一|全部)）)?[:：]\s*([^\n\r]+)/);
          if (!m) return null;
          const mode = m[1] === "任一" ? "any" : (m[1] === "全部" ? "all" : "single");
          const codes = [];
          const re = /`([^`]+)`/g;
          let hit;
          while ((hit = re.exec(m[2])) !== null) {{
            if (hit[1].trim()) codes.push(hit[1].trim());
          }}
          if (!codes.length) return null;
          return {{ mode, codes }};
        }}

        let opObs = null;
        let opScheduled = false;
        const root = document.getElementById("swagger-ui");

        function decorateOpPerms() {{
          if (!opPermMap.size) return;
          if (opObs) opObs.disconnect();
          try {{
            const auth = window.__flystemCurrentAuth || null;
            document.querySelectorAll("#swagger-ui .opblock").forEach(block => {{
              const methodEl = block.querySelector(".opblock-summary-method");
              const pathEl = block.querySelector(".opblock-summary-path");
              const summaryEl = block.querySelector(".opblock-summary");
              if (!methodEl || !pathEl || !summaryEl) return;
              const method = (methodEl.textContent || "").trim().toUpperCase();
              const path = (pathEl.getAttribute("data-path") || pathEl.textContent || "").trim();
              const spec = opPermMap.get(method + " " + path);
              if (!spec) return;
              let badge = summaryEl.querySelector(".flystem-op-perm");
              if (!badge) {{
                badge = document.createElement("span");
                badge.className = "flystem-op-perm";
                const authBtn = summaryEl.querySelector(".authorization__btn");
                if (authBtn) summaryEl.insertBefore(badge, authBtn);
                else summaryEl.appendChild(badge);
              }}
              const label = spec.mode === "any"
                ? spec.codes.join(" | ")
                : (spec.mode === "all" ? spec.codes.join(" & ") : spec.codes[0]);
              const ok = evalPermSpec(spec, auth);
              const nextClass = "flystem-op-perm" + (ok === true ? " granted" : (ok === false ? " denied" : ""));
              const nextText = (ok === true ? "✓ " : (ok === false ? "✗ " : "")) + label;
              const nextTitle = ok === true
                ? ("当前账号具备所需权限: " + label)
                : (ok === false ? ("当前账号缺少所需权限: " + label) : ("接口所需权限: " + label));
              if (badge.className !== nextClass) badge.className = nextClass;
              if (badge.textContent !== nextText) badge.textContent = nextText;
              if (badge.title !== nextTitle) badge.title = nextTitle;
            }});
          }} finally {{
            if (opObs && root) {{
              opObs.observe(root, {{ childList: true, subtree: true }});
            }}
          }}
        }}

        function scheduleDecorate() {{
          if (opScheduled) return;
          opScheduled = true;
          requestAnimationFrame(() => {{
            opScheduled = false;
            decorateOpPerms();
          }});
        }}

        window.__flystemDecorateOpPerms = scheduleDecorate;

        fetch("{openapi_json_path}", {{ credentials: "same-origin" }})
          .then(res => res.ok ? res.json() : null)
          .then(doc => {{
            if (!doc || !doc.paths) return;
            for (const [path, item] of Object.entries(doc.paths)) {{
              if (!item || typeof item !== "object") continue;
              for (const [method, op] of Object.entries(item)) {{
                if (!op || typeof op !== "object") continue;
                const spec = parsePermFromDesc(op.description);
                if (spec) {{
                  opPermMap.set(method.toUpperCase() + " " + path, spec);
                }}
              }}
            }}
            scheduleDecorate();
          }})
          .catch(() => {{}});

        if (root && typeof MutationObserver !== "undefined") {{
          opObs = new MutationObserver(() => {{ scheduleDecorate(); }});
          opObs.observe(root, {{ childList: true, subtree: true }});
        }}
      }})();{auth_bar_script}
    }};
  </script>
  {query_builder_html}
</body>
</html>"##
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn swagger_html_renders_login_bar_only_when_configured() {
        let plain = render_swagger_html(
            "/api/_openapi.json",
            DEFAULT_SWAGGER_CDN,
            "CoupletBot API — Swagger UI",
            None,
            None,
        );
        assert!(!plain.contains("flystem-auth-bar"));
        assert!(!plain.contains("flystem-qb-drawer"));
        assert!(plain.contains("preauthorizeApiKey"));
        assert!(plain.contains("<title>CoupletBot API — Swagger UI</title>"));

        let with_login = render_swagger_html(
            "/api/_openapi.json",
            DEFAULT_SWAGGER_CDN,
            "CoupletBot API — Swagger UI",
            Some(&SwaggerLoginConfig {
                login_page_path: "/login".to_string(),
                auth_api_base: "/api/auth".to_string(),
            }),
            Some("/api/_meta"),
        );
        assert!(with_login.contains("flystem-auth-bar"));
        assert!(with_login.contains("flystem-qb-drawer"));
        assert!(with_login.contains("fqb-cascader-popover"));
        assert!(with_login.contains("fqb-include-tags"));
        assert!(with_login.contains("/api/_meta"));
        assert!(!with_login.contains("__FLYSTEM_META_URL__"));
        assert!(with_login.contains("?popup=1&redirect="));
        assert!(with_login.contains("target=\"_blank\""));
        assert!(with_login.contains("flystem-auth-changed"));
        assert!(with_login.contains("/login"));
        assert!(with_login.contains("/api/auth"));
    }
}

//! 브라우저 관리 화면. TUI와 같은 명령을 보낸다. 계약: docs/specs/server.md "웹 관리 화면".

use std::sync::Arc;

use axum::{
    Json, Router,
    extract::{Request, State},
    http::{HeaderMap, StatusCode, header},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::{get, post},
};

use crate::{
    Service,
    admin::{Command, Reply},
    config::Config,
};

const HEADERS: [(header::HeaderName, &str); 4] = [
    (
        header::CONTENT_SECURITY_POLICY,
        "default-src 'none'; script-src 'self'; style-src 'unsafe-inline'; connect-src 'self'; \
         base-uri 'none'; form-action 'none'; frame-ancestors 'none'",
    ),
    (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
    (header::REFERRER_POLICY, "no-referrer"),
    (header::CACHE_CONTROL, "no-store"),
];

pub fn router(service: Arc<Service>) -> Router {
    let page = |kind, body: &'static str| get(async move || ([(header::CONTENT_TYPE, kind)], body));
    Router::new()
        .route(
            "/admin",
            page(
                "text/html; charset=utf-8",
                include_str!("../web/admin.html"),
            ),
        )
        .route(
            "/admin/app.js",
            page(
                "text/javascript; charset=utf-8",
                include_str!("../web/admin.js"),
            ),
        )
        .route("/admin/api", post(command))
        .layer(middleware::from_fn_with_state(service.clone(), guard))
        .with_state(service)
}

/// 사용자를 모르면 열지 않는다. 이름을 이 컴퓨터로 바꿔치기한 웹 페이지(DNS rebinding)는 헤더를 지어낼 수
/// 있으므로 `tailscale serve`가 그대로 넘기는 Host도 본다.
fn admitted(config: &Config, headers: &HeaderMap) -> bool {
    let text = |name: &str| headers.get(name).and_then(|v| v.to_str().ok());
    let host = text("host").map(|h| h.split(':').next().unwrap_or_default());
    !config.users.is_empty()
        && config.admits(text("tailscale-user-login"))
        && host.is_some_and(|h| h.to_ascii_lowercase().ends_with(".ts.net"))
}

async fn guard(State(service): State<Arc<Service>>, request: Request, next: Next) -> Response {
    let config = service.store.get();
    let mut response = if !config.web {
        StatusCode::NOT_FOUND.into_response()
    } else if admitted(&config, request.headers()) {
        next.run(request).await
    } else {
        StatusCode::FORBIDDEN.into_response()
    };
    for (name, value) in HEADERS {
        response
            .headers_mut()
            .insert(name, header::HeaderValue::from_static(value));
    }
    response
}

/// 다른 사이트의 페이지는 이 헤더를 붙이려면 CORS 허락을 받아야 하는데 서버는 허락하지 않는다.
async fn command(
    State(service): State<Arc<Service>>,
    headers: HeaderMap,
    Json(command): Json<Command>,
) -> Result<Json<Reply>, StatusCode> {
    // 누가 어디로 들어오는지와 클라우드 API 키는 이 컴퓨터에서만 바꾼다. 원격에서 권한을 넓히거나 스스로 막히지 않는다.
    let local_only = matches!(
        command,
        Command::Listen(_) | Command::Users(_) | Command::Web(_) | Command::SetSecret { .. }
    );
    let has_admin_header =
        headers.contains_key("x-weft-admin") || headers.contains_key("x-libreomi-admin");
    if local_only || !has_admin_header {
        return Err(StatusCode::FORBIDDEN);
    }
    if command != Command::Status {
        log::info!("event=web_command");
    }
    tokio::task::spawn_blocking(move || service.execute(command))
        .await
        .map(Json)
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    /// 아이콘은 없어도 오류 없이 빈칸이 된다. 아이콘의 id가 다른 요소와 겹치면 스크립트가 엉뚱한 것을 잡는다.
    #[test]
    fn icons_exist_and_ids_are_unique() {
        let html = include_str!("../web/admin.html");
        let js = include_str!("../web/admin.js");
        let after = |text: &str, mark: &str| -> Vec<String> {
            text.split(mark)
                .skip(1)
                .map(|rest| rest.split('"').next().unwrap_or_default().to_owned())
                .collect()
        };
        let ids = after(html, " id=\"");
        let unique: BTreeSet<_> = ids.iter().collect();
        assert_eq!(ids.len(), unique.len());
        let icons: Vec<_> = ids.iter().filter_map(|id| id.strip_prefix("i-")).collect();
        assert!(!icons.is_empty());
        for used in after(html, "<use href=\"#i-") {
            assert!(icons.contains(&used.as_str()), "{used}");
        }
        for icon in icons {
            let used =
                html.contains(&format!("#i-{icon}\"")) || js.contains(&format!("\"{icon}\""));
            assert!(used, "쓰지 않는 아이콘 {icon}");
        }
    }

    /// OQ-1: 웹 화면에는 클라우드 API 키 입력·삭제 UI가 없어야 한다.
    #[test]
    fn web_assets_have_no_secret_mutation_or_password_inputs() {
        let html = include_str!("../web/admin.html");
        let js = include_str!("../web/admin.js");
        assert!(!html.contains("type=\"password\""));
        assert!(!js.contains("set_secret"));
        assert!(html.contains("data-view=\"routing\""));
        assert!(js.contains("set_stt_routing"));
        assert!(js.contains("set_llm_routing"));
        assert!(js.contains("set_overload_limits"));
    }
}

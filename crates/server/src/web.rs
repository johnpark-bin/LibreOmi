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

/// 사용자를 모르면 열지 않는다. 이름을 이 Mac으로 바꿔치기한 웹 페이지(DNS rebinding)는 헤더를 지어낼 수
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
    // 누가 어디로 들어오는지는 이 Mac에서만 바꾼다. 원격에서 권한을 넓히거나 스스로 막히지 않는다.
    let local_only = matches!(
        command,
        Command::Listen(_) | Command::Users(_) | Command::Web(_)
    );
    if local_only || !headers.contains_key("x-libreomi-admin") {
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

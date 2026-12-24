//! 백엔드들이 함께 쓰는 HTTP와 실패 분류.

use std::{
    sync::mpsc::{self, RecvTimeoutError},
    thread,
    time::Duration,
};

use serde_json::Value;

use super::{BackendError, BackendResult, Cancel};

pub const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
const CANCEL_POLL: Duration = Duration::from_millis(200);
const MAX_REASON_CHARS: usize = 200;

/// 상태 코드를 오류로 바꾸지 않는 에이전트. `total`은 연결부터 응답 본문까지의 상한이다.
pub fn agent(total: Duration) -> ureq::Agent {
    ureq::Agent::config_builder()
        .http_status_as_error(false)
        .timeout_connect(Some(CONNECT_TIMEOUT))
        .timeout_global(Some(total))
        .user_agent("LibreOmi")
        .build()
        .into()
}

/// 블로킹 호출을 따로 돌리고 취소되면 바로 돌아온다.
/// 버려진 호출은 자기 시간 제한이 지나면 끝난다.
pub fn cancellable<T: Send + 'static>(
    cancel: &Cancel,
    call: impl FnOnce() -> BackendResult<T> + Send + 'static,
) -> BackendResult<T> {
    cancel.check()?;
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        // 받는 쪽이 취소로 떠났으면 결과를 버린다.
        let _ = tx.send(call());
    });
    loop {
        match rx.recv_timeout(CANCEL_POLL) {
            Ok(result) => return result,
            Err(RecvTimeoutError::Timeout) => cancel.check()?,
            Err(RecvTimeoutError::Disconnected) => {
                return Err(BackendError::Retryable("request thread died".into()));
            }
        }
    }
}

/// 응답을 받지 못한 실패. 주소가 잘못됐을 때만 다시 해도 소용없다.
pub fn transport_error(error: ureq::Error) -> BackendError {
    match error {
        ureq::Error::BadUri(_) | ureq::Error::Http(_) => {
            BackendError::Permanent("invalid address".into())
        }
        other => BackendError::Retryable(short(&other.to_string())),
    }
}

/// 2xx가 아닌 응답을 분류한다. 본문에서는 오류 설명만 짧게 꺼낸다.
pub fn status_error(status: u16, body: &str) -> BackendError {
    let json: Option<Value> = serde_json::from_str(body).ok();
    let reason = json
        .as_ref()
        .and_then(|v| {
            [
                "/error/message",
                "/0/error/message",
                "/message",
                "/err_msg",
                "/error",
            ]
            .iter()
            .find_map(|path| v.pointer(path)?.as_str())
        })
        .unwrap_or_default();
    let message = format!("HTTP {status} {}", short(reason))
        .trim_end()
        .to_owned();
    if is_retryable(status) {
        BackendError::Retryable(message)
    } else {
        BackendError::Permanent(message)
    }
}

pub fn is_retryable(status: u16) -> bool {
    matches!(status, 408 | 429 | 500..=599)
}

fn short(text: &str) -> String {
    text.chars().take(MAX_REASON_CHARS).collect()
}

/// 본문을 읽고 2xx면 JSON으로 해석한다.
pub fn read_json(
    response: Result<ureq::http::Response<ureq::Body>, ureq::Error>,
) -> BackendResult<Value> {
    let mut response = response.map_err(transport_error)?;
    let status = response.status().as_u16();
    let body = response
        .body_mut()
        .read_to_string()
        .map_err(transport_error)?;
    if !(200..300).contains(&status) {
        return Err(status_error(status, &body));
    }
    serde_json::from_str(&body)
        .map_err(|_| BackendError::Retryable("response is not valid JSON".into()))
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use super::*;

    #[test]
    fn statuses_are_split_by_whether_retrying_helps() {
        for status in [408, 429, 500, 503, 529] {
            assert!(
                matches!(status_error(status, ""), BackendError::Retryable(_)),
                "{status}"
            );
        }
        for status in [400, 401, 403, 404, 413, 422, 426] {
            assert!(
                matches!(status_error(status, ""), BackendError::Permanent(_)),
                "{status}"
            );
        }
    }

    #[test]
    fn messages_quote_only_a_short_reason() {
        let body = format!(r#"{{"error": {{"message": "{}"}}}}"#, "가".repeat(500));
        let message = status_error(401, &body).to_string();
        assert_eq!(message.chars().count(), "HTTP 401 ".len() + 200);
        // 모르는 모양의 본문은 옮기지 않는다. 입력이 되돌아왔을 수 있다.
        assert_eq!(status_error(400, "secret text").to_string(), "HTTP 400");
        assert_eq!(
            status_error(400, r#"[{"error":{"message":"bad key"}}]"#).to_string(),
            "HTTP 400 bad key"
        );
    }

    #[test]
    fn cancelling_returns_without_waiting_for_the_call() {
        let cancel = Cancel::default();
        let from_other_thread = cancel.clone();
        thread::spawn(move || {
            thread::sleep(Duration::from_millis(50));
            from_other_thread.cancel();
        });
        let started = Instant::now();
        let result = cancellable(&cancel, || {
            thread::sleep(Duration::from_secs(5));
            Ok(())
        });
        assert_eq!(result, Err(BackendError::Cancelled));
        assert!(started.elapsed() < Duration::from_secs(1));
        assert_eq!(cancellable(&Cancel::default(), || Ok(7)), Ok(7));
    }

    #[test]
    fn an_unreachable_host_is_retryable_and_a_bad_address_is_not() {
        let get = |url: &str| read_json(agent(Duration::from_secs(2)).get(url).call());
        assert!(matches!(
            get("http://127.0.0.1:9/"),
            Err(BackendError::Retryable(_))
        ));
        assert!(matches!(get("not a url"), Err(BackendError::Permanent(_))));
    }
}

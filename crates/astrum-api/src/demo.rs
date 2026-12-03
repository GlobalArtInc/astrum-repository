use astrum_security::ip_allow::decode_path;
use axum::extract::{Request, State};
use axum::http::{Method, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use serde_json::json;

use crate::AppState;

pub const REFUSED_MESSAGE: &str = "This server is a read-only demo: nothing can be changed here";

const READ_ONLY_POSTS: [&str; 1] = ["/service/rest/internal/ui/content-selectors/preview"];

pub async fn guard(State(state): State<AppState>, request: Request, next: Next) -> Response {
    if !state.demo() || !refused(request.method(), request.uri().path()) {
        return next.run(request).await;
    }
    denied()
}

fn refused(method: &Method, raw_path: &str) -> bool {
    if matches!(*method, Method::GET | Method::HEAD | Method::OPTIONS) {
        return false;
    }
    let Some(decoded) = decode_path(raw_path) else {
        return true;
    };
    let unencoded = decoded == raw_path;
    let read_only = *method == Method::POST && READ_ONLY_POSTS.contains(&decoded.as_str());
    !(unencoded && read_only)
}

fn denied() -> Response {
    (
        StatusCode::FORBIDDEN,
        axum::Json(json!({"message": REFUSED_MESSAGE})),
    )
        .into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    const PREVIEW: &str = "/service/rest/internal/ui/content-selectors/preview";

    fn method(name: &str) -> Method {
        Method::from_bytes(name.as_bytes()).unwrap()
    }

    #[test]
    fn safe_methods_pass_on_any_path() {
        for name in ["GET", "HEAD", "OPTIONS"] {
            for path in ["/", "/service/rest/v1/repositories", "/%FF", "/mcp"] {
                assert!(!refused(&method(name), path), "{name} {path}");
            }
        }
    }

    #[test]
    fn every_other_method_is_refused() {
        for name in [
            "POST", "PUT", "PATCH", "DELETE", "PROPFIND", "TRACE", "CONNECT", "MKCOL", "LOCK",
            "get", "Post",
        ] {
            assert!(
                refused(&method(name), "/service/rest/v1/repositories"),
                "{name}"
            );
        }
    }

    #[test]
    fn the_read_only_post_passes_only_as_written() {
        assert!(!refused(&Method::POST, PREVIEW));
        assert!(refused(&Method::PUT, PREVIEW));
        assert!(refused(&Method::PATCH, PREVIEW));
        assert!(refused(&Method::DELETE, PREVIEW));
        for near in [
            "/service/rest/internal/ui/content-selectors/preview/",
            "/service/rest/internal/ui/content-selectors/Preview",
            "/SERVICE/rest/internal/ui/content-selectors/preview",
            "/service/rest/internal/ui/content-selectors/preview/..",
            "/service/rest/internal/ui/content-selectors/x/../preview",
            "/service/rest/internal/ui//content-selectors/preview",
            "//service/rest/internal/ui/content-selectors/preview",
            "/service/rest/internal/ui/content-selectors/%70review",
            "/service/rest/internal/ui/content-selectors%2Fpreview",
            "/service/rest/internal/ui/content-selectors/preview%00",
            "/service/rest/internal/ui/content-selectors/preview%FF",
            "/service/rest/internal/ui/content-selectors/previewx",
            "/service/rest/internal/ui/content-selectors",
            "/service/rest/internal/ui/content-selectors/preview;x",
        ] {
            assert!(refused(&Method::POST, near), "{near}");
        }
    }

    #[test]
    fn an_undecodable_path_is_refused() {
        assert!(refused(&Method::POST, "/service/rest/%FF"));
        assert!(refused(&Method::POST, "/service/rest/a%00b"));
    }
}

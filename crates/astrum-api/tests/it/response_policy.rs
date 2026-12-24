use crate::support;

use std::sync::Arc;

use axum::Router;
use axum::body::Body;
use axum::http::{Method, Request, StatusCode, header};
use serde_json::json;
use support::{Auth, Fixture};
use tower::ServiceExt;

const POLICY: &str = "default-src 'none'; style-src 'unsafe-inline'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'";

#[tokio::test]
async fn answers_built_outside_the_content_server_get_the_default_policy() {
    let fixture = Fixture::new().await;
    astrum_blob::bootstrap(fixture.state.db().conn(), fixture.data.path())
        .await
        .unwrap();
    fixture
        .state
        .content()
        .register(Arc::new(astrum_format_raw::Raw));
    let created = fixture
        .call(
            Method::POST,
            "/service/rest/v1/repositories/raw/hosted",
            Auth::Admin,
            Some(json!({
                "name": "pages",
                "online": true,
                "storage": {"blobStoreName": "default", "strictContentTypeValidation": true, "writePolicy": "ALLOW"}
            })),
        )
        .await;
    assert_eq!(created.status, StatusCode::CREATED, "{}", created.text());
    let directory = fixture
        .send(
            Method::GET,
            "/repository/pages/",
            Auth::Admin,
            None,
            &[
                ("accept", "text/html,application/xhtml+xml,*/*;q=0.8"),
                ("sec-fetch-mode", "navigate"),
            ],
        )
        .await;
    assert!(
        directory.headers[header::CONTENT_TYPE]
            .to_str()
            .unwrap()
            .starts_with("text/html"),
        "{:?}",
        directory.headers
    );
    let listed = fixture
        .call(
            Method::GET,
            "/service/rest/v1/repositories",
            Auth::Admin,
            None,
        )
        .await;
    let refused = fixture
        .call(
            Method::GET,
            "/service/rest/v1/repositories",
            Auth::Basic("admin", "not-the-password"),
            None,
        )
        .await;
    for (name, reply, status) in [
        ("directory", &directory, StatusCode::NOT_FOUND),
        ("listed", &listed, StatusCode::OK),
        ("refused", &refused, StatusCode::UNAUTHORIZED),
    ] {
        assert_eq!(reply.status, status, "{name}: {}", reply.text());
        assert_eq!(
            reply
                .headers
                .get_all(header::CONTENT_SECURITY_POLICY)
                .iter()
                .collect::<Vec<_>>(),
            [POLICY],
            "{name}"
        );
        assert_eq!(
            reply.headers[header::X_CONTENT_TYPE_OPTIONS],
            "nosniff",
            "{name}"
        );
    }
}

#[tokio::test]
async fn a_fallback_added_after_the_api_gets_no_policy_headers() {
    let fixture = Fixture::new().await;
    let interface = Router::new().fallback(|| async { "interface" });
    let routes =
        astrum_api::routes_with(fixture.state.clone(), Router::new()).fallback_service(interface);
    let app = astrum_api::on_domains(fixture.state.clone(), routes);
    let response = app
        .oneshot(
            Request::builder()
                .uri("/browse/pages")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert!(
        response
            .headers()
            .get(header::CONTENT_SECURITY_POLICY)
            .is_none()
    );
    assert!(
        response
            .headers()
            .get(header::X_CONTENT_TYPE_OPTIONS)
            .is_none()
    );
}

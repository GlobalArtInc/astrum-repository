use crate::support;
use crate::ui_support;

use axum::body::Body;
use axum::http::{Method, StatusCode, header};
use serde_json::{Value, json};
use support::{Auth, Fixture, Reply};
use ui_support::{anonymous, get, names, put, raw_hosted, ready};

const SPEC: &str = include_str!("../../src/routes/support/openapi.json");
const STATE: &str = "/service/rest/internal/ui/state";
const PREVIEW: &str = "/service/rest/internal/ui/content-selectors/preview";
const REPOSITORIES: &str = "/service/rest/v1/repositories";
const CREATE_RAW: &str = "/service/rest/v1/repositories/raw/hosted";

async fn demo() -> Fixture {
    let fixture = ready().await;
    anonymous(&fixture, true).await;
    raw_hosted(&fixture, "files").await;
    put(&fixture, "/repository/files/a/one.txt", "one").await;
    fixture.state.set_demo(true);
    fixture
}

fn refused(reply: &Reply, what: &str) {
    assert_eq!(
        reply.status,
        StatusCode::FORBIDDEN,
        "{what}: {}",
        reply.text()
    );
    assert_eq!(
        reply.json(),
        json!({"message": astrum_api::demo::REFUSED_MESSAGE}),
        "{what}"
    );
    assert!(
        !reply.headers.contains_key(header::WWW_AUTHENTICATE),
        "{what}"
    );
}

fn raw_repository(name: &str) -> Value {
    json!({
        "name": name,
        "online": true,
        "storage": {"blobStoreName": "default", "strictContentTypeValidation": false, "writePolicy": "ALLOW"},
        "raw": {"contentDisposition": "INLINE"}
    })
}

async fn repositories(fixture: &Fixture) -> Vec<String> {
    let reply = get(fixture, REPOSITORIES, Auth::Admin).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.text());
    let mut found = names(&reply.json(), "name");
    found.sort();
    found
}

async fn ui_state(fixture: &Fixture, auth: Auth<'_>) -> Value {
    let reply = fixture
        .send(Method::GET, STATE, auth, None, &[("x-astrum-ui", "true")])
        .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.text());
    reply.json()
}

#[tokio::test]
async fn anonymous_visitors_read_in_demo_mode() {
    let fixture = demo().await;
    let state = ui_state(&fixture, Auth::None).await;
    assert_eq!(state["demo"], true);
    assert_eq!(state["adminPasswordFile"], Value::Null);
    let admin = ui_state(&fixture, Auth::Admin).await;
    assert_eq!(admin["user"]["userId"], "admin");
    assert_eq!(admin["adminPasswordFile"], Value::Null);
    let listing = get(&fixture, REPOSITORIES, Auth::None).await;
    assert_eq!(listing.status, StatusCode::OK, "{}", listing.text());
    assert_eq!(names(&listing.json(), "name"), ["files"]);
    let file = get(&fixture, "/repository/files/a/one.txt", Auth::None).await;
    assert_eq!(file.status, StatusCode::OK);
    assert_eq!(file.text(), "one");
}

#[tokio::test]
async fn an_administrator_changes_nothing_in_demo_mode() {
    let fixture = demo().await;
    let created = fixture
        .call(
            Method::POST,
            CREATE_RAW,
            Auth::Admin,
            Some(raw_repository("made")),
        )
        .await;
    refused(&created, "create a repository");
    let uploaded = fixture
        .send_body(
            Method::PUT,
            "/repository/files/b/two.txt",
            Auth::Admin,
            Body::from("two"),
            &[],
        )
        .await;
    refused(&uploaded, "upload");
    let removed = fixture
        .call(
            Method::DELETE,
            "/service/rest/v1/repositories/files",
            Auth::Admin,
            None,
        )
        .await;
    refused(&removed, "delete a repository");
    for name in ["DELETE", "PATCH", "PROPFIND", "MKCOL"] {
        let method = Method::from_bytes(name.as_bytes()).unwrap();
        let reply = fixture
            .call(method, "/repository/files/a/one.txt", Auth::Admin, None)
            .await;
        refused(&reply, name);
    }
    let mcp = fixture
        .call(
            Method::POST,
            "/mcp",
            Auth::Admin,
            Some(json!({"jsonrpc": "2.0", "id": 1, "method": "ping"})),
        )
        .await;
    refused(&mcp, "mcp");
    let signed_in = fixture
        .call(
            Method::POST,
            "/service/rest/internal/session",
            Auth::None,
            Some(json!({"username": "admin", "password": fixture.admin_password})),
        )
        .await;
    refused(&signed_in, "sign in");
    assert!(!signed_in.headers.contains_key(header::SET_COOKIE));

    assert_eq!(repositories(&fixture).await, ["files"]);
    let missing = get(&fixture, "/repository/files/b/two.txt", Auth::Admin).await;
    assert_eq!(missing.status, StatusCode::NOT_FOUND);
    let kept = get(&fixture, "/repository/files/a/one.txt", Auth::Admin).await;
    assert_eq!(kept.status, StatusCode::OK);
}

#[tokio::test]
async fn the_selector_preview_still_answers_in_demo_mode() {
    let fixture = demo().await;
    let body = json!({"expression": "path =^ \"/a/\""});
    let reply = fixture
        .call(Method::POST, PREVIEW, Auth::Admin, Some(body.clone()))
        .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.text());
    assert_eq!(reply.json()["items"][0]["path"], "/a/one.txt");
    for near in [
        "/service/rest/internal/ui/content-selectors/%70review",
        "/service/rest/internal/ui/content-selectors/preview/",
    ] {
        let reply = fixture
            .call(Method::POST, near, Auth::Admin, Some(body.clone()))
            .await;
        refused(&reply, near);
    }
    let put = fixture
        .call(Method::PUT, PREVIEW, Auth::Admin, Some(body))
        .await;
    refused(&put, "PUT preview");
}

#[tokio::test]
async fn every_documented_change_is_refused_in_demo_mode() {
    let fixture = demo().await;
    let spec: Value = serde_json::from_str(SPEC).unwrap();
    let mut sent = 0;
    for (path, operations) in spec["paths"].as_object().unwrap() {
        let concrete: Vec<&str> = path
            .split('/')
            .map(|segment| match segment.starts_with('{') {
                true => "demo-sweep",
                false => segment,
            })
            .collect();
        let uri = format!("/service/rest{}", concrete.join("/"));
        for name in operations.as_object().unwrap().keys() {
            if matches!(name.as_str(), "get" | "head" | "options") {
                continue;
            }
            let method = Method::from_bytes(name.to_ascii_uppercase().as_bytes()).unwrap();
            if method == Method::POST && uri == PREVIEW {
                continue;
            }
            let reply = fixture
                .call(method.clone(), &uri, Auth::Admin, Some(json!({})))
                .await;
            refused(&reply, &format!("{method} {uri}"));
            sent += 1;
        }
    }
    assert!(sent >= 250, "only {sent} changes were tried");
    assert_eq!(repositories(&fixture).await, ["files"]);
}

#[tokio::test]
async fn the_guard_is_inert_while_demo_mode_is_off() {
    let fixture = ready().await;
    let state = ui_state(&fixture, Auth::None).await;
    assert_eq!(state["demo"], false);
    assert!(state["adminPasswordFile"].is_string());
    let admin = ui_state(&fixture, Auth::Admin).await;
    assert_eq!(admin["user"]["userId"], "admin");
    assert!(admin["adminPasswordFile"].is_string());
    let created = fixture
        .call(
            Method::POST,
            CREATE_RAW,
            Auth::Admin,
            Some(raw_repository("made")),
        )
        .await;
    assert_eq!(created.status, StatusCode::CREATED, "{}", created.text());
    fixture.state.set_demo(true);
    let refused_now = fixture
        .call(
            Method::POST,
            CREATE_RAW,
            Auth::Admin,
            Some(raw_repository("later")),
        )
        .await;
    refused(&refused_now, "create while on");
    fixture.state.set_demo(false);
    let created = fixture
        .call(
            Method::POST,
            CREATE_RAW,
            Auth::Admin,
            Some(raw_repository("again")),
        )
        .await;
    assert_eq!(created.status, StatusCode::CREATED, "{}", created.text());
    assert_eq!(repositories(&fixture).await, ["again", "made"]);
}

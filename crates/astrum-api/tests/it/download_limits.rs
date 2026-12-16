use crate::support;

use std::net::SocketAddr;
use std::sync::Arc;
use std::time::{Duration, Instant};

use astrum_api::router;
use astrum_security::catalogue::ADMIN_USER;
use axum::body::Body;
use axum::extract::ConnectInfo;
use axum::http::{Method, Request, StatusCode, header};
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use serde_json::{Value, json};
use support::{Auth, Fixture};
use tower::ServiceExt;

const CAPABILITIES: &str = "/service/rest/v1/capabilities";
const LIMITS: &str = "downloads.limits";
const FILE: &str = "/repository/downloads/file.bin";
const FIRST: &str = "198.51.100.1";
const SECOND: &str = "198.51.100.2";

async fn ready() -> Fixture {
    let mut fixture = Fixture::new().await;
    fixture.trust(&["10.0.0.0/8"]);
    fixture.peer = Some("10.0.0.1".parse().unwrap());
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
                "name": "downloads",
                "online": true,
                "storage": {
                    "blobStoreName": "default",
                    "strictContentTypeValidation": true,
                    "writePolicy": "ALLOW"
                },
                "raw": {"contentDisposition": "INLINE"}
            })),
        )
        .await;
    assert_eq!(created.status, StatusCode::CREATED, "{}", created.text());
    fixture
}

async fn configure(fixture: &Fixture, properties: Value) -> Value {
    let created = fixture
        .call(
            Method::POST,
            CAPABILITIES,
            Auth::Admin,
            Some(json!({
                "type": LIMITS,
                "enabled": true,
                "notes": "",
                "properties": properties
            })),
        )
        .await;
    assert_eq!(created.status, StatusCode::CREATED, "{}", created.text());
    created.json()
}

async fn limits(
    fixture: &Fixture,
    requests_per_second: u32,
    burst: u32,
    max_concurrent: u32,
    bytes_per_second: u32,
) -> Value {
    configure(
        fixture,
        json!({
            "requestsPerSecond": requests_per_second.to_string(),
            "burst": burst.to_string(),
            "maxConcurrent": max_concurrent.to_string(),
            "bytesPerSecond": bytes_per_second.to_string()
        }),
    )
    .await
}

async fn upload(fixture: &Fixture, body: Vec<u8>) {
    let reply = fixture
        .send_body(Method::PUT, FILE, Auth::Admin, Body::from(body), &[])
        .await;
    assert_eq!(reply.status, StatusCode::CREATED, "{}", reply.text());
}

async fn get_from(fixture: &Fixture, address: &str) -> support::Reply {
    fixture
        .send(
            Method::GET,
            FILE,
            Auth::Admin,
            None,
            &[("x-forwarded-for", address)],
        )
        .await
}

fn request(fixture: &Fixture, method: Method, address: &str) -> Request<Body> {
    let encoded = STANDARD.encode(format!("{ADMIN_USER}:{}", fixture.admin_password));
    Request::builder()
        .method(method)
        .uri(FILE)
        .header(header::AUTHORIZATION, format!("Basic {encoded}"))
        .header("x-forwarded-for", address)
        .extension(ConnectInfo(SocketAddr::new(fixture.peer.unwrap(), 40000)))
        .body(Body::empty())
        .unwrap()
}

#[tokio::test]
async fn the_download_limits_capability_is_listed_stored_and_described() {
    let fixture = ready().await;
    let types = fixture
        .call(
            Method::GET,
            &format!("{CAPABILITIES}/types"),
            Auth::Admin,
            None,
        )
        .await
        .json();
    let kind = types
        .as_array()
        .unwrap()
        .iter()
        .find(|kind| kind["id"] == LIMITS)
        .expect("the download limits type is listed");
    assert_eq!(kind["name"], "Downloads: Limits");
    let fields: Vec<_> = kind["formFields"]
        .as_array()
        .unwrap()
        .iter()
        .map(|field| field["id"].as_str().unwrap())
        .collect();
    assert_eq!(
        fields,
        [
            "requestsPerSecond",
            "burst",
            "maxConcurrent",
            "bytesPerSecond"
        ]
    );

    let created = limits(&fixture, 2, 3, 4, 5000).await;
    assert_eq!(created["type"], LIMITS);
    assert_eq!(created["state"], "active");
    assert_eq!(created["tags"]["Category"], "Security");
    assert_eq!(created["properties"]["requestsPerSecond"], "2");
    assert_eq!(
        created["description"],
        "2 download requests per second per client (burst 3); 4 concurrent downloads; 5000 bytes per second"
    );

    let invalid = fixture
        .call(
            Method::PUT,
            &format!("{CAPABILITIES}/{LIMITS}"),
            Auth::Admin,
            Some(json!({"enabled": true, "notes": "", "properties": {"requestsPerSecond": "-1"}})),
        )
        .await;
    assert_eq!(invalid.status, StatusCode::BAD_REQUEST);
    assert_eq!(invalid.json()[0]["id"], "properties.requestsPerSecond");

    let listed = fixture
        .call(Method::GET, CAPABILITIES, Auth::Admin, None)
        .await
        .json();
    let found = listed
        .as_array()
        .unwrap()
        .iter()
        .find(|capability| capability["type"] == LIMITS)
        .unwrap();
    assert_eq!(found["properties"]["bytesPerSecond"], "5000");
}

#[tokio::test]
async fn requests_from_one_address_are_limited_without_touching_other_addresses() {
    let fixture = ready().await;
    upload(&fixture, b"hello".to_vec()).await;
    limits(&fixture, 1, 2, 0, 0).await;

    for _ in 0..2 {
        let reply = get_from(&fixture, FIRST).await;
        assert_eq!(reply.status, StatusCode::OK);
        assert_eq!(reply.text(), "hello");
    }
    let refused = get_from(&fixture, FIRST).await;
    assert_eq!(refused.status, StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(refused.text(), "too many download requests");
    let wait: u64 = refused.headers[header::RETRY_AFTER]
        .to_str()
        .unwrap()
        .parse()
        .unwrap();
    assert!(wait >= 1, "{wait}");

    let other = get_from(&fixture, SECOND).await;
    assert_eq!(other.status, StatusCode::OK);
    assert_eq!(other.text(), "hello");

    let first_v6 = get_from(&fixture, "2001:db8:1:2::1").await;
    assert_eq!(first_v6.status, StatusCode::OK);
    let same_prefix = get_from(&fixture, "2001:db8:1:2:ffff::9").await;
    assert_eq!(same_prefix.status, StatusCode::OK);
    let third_in_prefix = get_from(&fixture, "2001:db8:1:2:eeee::5").await;
    assert_eq!(third_in_prefix.status, StatusCode::TOO_MANY_REQUESTS);
    let next_prefix = get_from(&fixture, "2001:db8:1:3::1").await;
    assert_eq!(next_prefix.status, StatusCode::OK);

    let disabled = fixture
        .call(
            Method::PUT,
            &format!("{CAPABILITIES}/{LIMITS}"),
            Auth::Admin,
            Some(json!({
                "enabled": false,
                "notes": "",
                "properties": {
                    "requestsPerSecond": "1",
                    "burst": "2",
                    "maxConcurrent": "0",
                    "bytesPerSecond": "0"
                }
            })),
        )
        .await;
    assert_eq!(disabled.status, StatusCode::OK, "{}", disabled.text());
    let allowed = get_from(&fixture, FIRST).await;
    assert_eq!(allowed.status, StatusCode::OK);
}

#[tokio::test]
async fn a_running_download_takes_the_only_concurrent_slot_until_its_body_is_dropped() {
    let fixture = ready().await;
    upload(&fixture, b"hello".to_vec()).await;
    limits(&fixture, 0, 0, 1, 0).await;

    let held = router(fixture.state.clone())
        .oneshot(request(&fixture, Method::GET, FIRST))
        .await
        .unwrap();
    assert_eq!(held.status(), StatusCode::OK);

    let head = fixture
        .send(
            Method::HEAD,
            FILE,
            Auth::Admin,
            None,
            &[("x-forwarded-for", FIRST)],
        )
        .await;
    assert_eq!(head.status, StatusCode::OK);
    assert!(head.body.is_empty());

    let refused = get_from(&fixture, SECOND).await;
    assert_eq!(refused.status, StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(refused.text(), "too many concurrent downloads");
    assert_eq!(refused.headers[header::RETRY_AFTER], "1");

    drop(held);
    let allowed = get_from(&fixture, FIRST).await;
    assert_eq!(allowed.status, StatusCode::OK);
    assert_eq!(allowed.text(), "hello");
}

#[tokio::test]
async fn bandwidth_limits_pace_the_body_of_a_download() {
    let fixture = ready().await;
    let content: Vec<u8> = (0..32 * 1024).map(|index| (index % 251) as u8).collect();
    upload(&fixture, content.clone()).await;
    limits(&fixture, 0, 0, 0, 32 * 1024).await;

    let started = Instant::now();
    let reply = get_from(&fixture, FIRST).await;
    let elapsed = started.elapsed();

    assert_eq!(reply.status, StatusCode::OK);
    assert_eq!(reply.body, content);
    assert!(
        elapsed >= Duration::from_millis(900),
        "the {}-byte download returned after {elapsed:?}",
        content.len()
    );
}

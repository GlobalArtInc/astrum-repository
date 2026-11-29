use crate::support;
use crate::swift::{publish, source};

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use astrum_content::store;
use astrum_security::ssrf::{SSRF_KEY, SsrfProtection};
use axum::Router;
use axum::extract::State;
use axum::http::{HeaderMap, HeaderName, HeaderValue, Method, StatusCode, Uri, header};
use axum::response::{IntoResponse, Response};
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use support::{Auth, Fixture, Reply};

const JSON: &str = "application/vnd.swift.registry.v1+json";
const SWIFT: &str = "application/vnd.swift.registry.v1+swift";
const ZIP: &str = "application/vnd.swift.registry.v1+zip";
const MANIFEST: &str = "// swift-tools-version:5.7\nimport PackageDescription\n";
const VARIANT: &str = "// swift-tools-version: 5.9\nimport PackageDescription\n";

type Answer = (Vec<(String, String)>, Vec<u8>);

#[derive(Clone, Default)]
struct Remote {
    address: String,
    answers: Arc<Mutex<BTreeMap<String, Answer>>>,
    asked: Arc<Mutex<Vec<(String, String)>>>,
    down: Arc<AtomicBool>,
}

impl Remote {
    fn answer(&self, key: &str, headers: &[(&str, String)], body: impl Into<Vec<u8>>) {
        let headers = headers
            .iter()
            .map(|(name, value)| ((*name).to_owned(), value.clone()))
            .collect();
        self.answers
            .lock()
            .unwrap()
            .insert(key.to_owned(), (headers, body.into()));
    }

    fn asked(&self, key: &str) -> Vec<String> {
        self.asked
            .lock()
            .unwrap()
            .iter()
            .filter(|(asked, _)| asked == key)
            .map(|(_, accept)| accept.clone())
            .collect()
    }

    fn listing(&self, package: &str, versions: &[&str]) {
        let mut releases = serde_json::Map::new();
        for version in versions {
            releases.insert(
                (*version).to_owned(),
                json!({"url": format!("http://{}/{package}/{version}", self.address)}),
            );
        }
        releases.insert(
            "0.9.0".to_owned(),
            json!({"problem": {"status": 410, "title": "Gone", "detail": "removed"}}),
        );
        releases.insert("../0.1.0".to_owned(), json!({}));
        self.answer(
            &format!("/{package}"),
            &[
                ("content-type", "application/json".to_owned()),
                (
                    "link",
                    format!(
                        "<http://{}/{package}/{}>; rel=\"latest-version\"",
                        self.address, versions[0]
                    ),
                ),
            ],
            json!({"releases": releases}).to_string(),
        );
    }

    fn release(
        &self,
        package: &str,
        version: &str,
        archive: &[u8],
        checksum_of: &[u8],
        digest_of: &[u8],
    ) {
        let path = format!("/{package}/{version}");
        let document = json!({
            "id": package.replace('/', "."),
            "version": version,
            "resources": [{"name": "source-archive", "type": "application/zip", "checksum": sha(checksum_of)}],
            "metadata": {
                "description": "One linked list",
                "repositoryURLs": ["https://github.com/mona/LinkedList.git"],
                "author": {"name": "Mona"}
            },
            "publishedAt": "2026-11-01T00:00:00.000Z",
        });
        self.answer(
            &path,
            &[
                ("content-type", "application/json".to_owned()),
                (
                    "link",
                    format!("<http://{}{path}>; rel=\"latest-version\"", self.address),
                ),
            ],
            document.to_string(),
        );
        self.answer(
            &format!("{path}/Package.swift"),
            &[
                ("content-type", "text/x-swift".to_owned()),
                (
                    "content-disposition",
                    "attachment; filename=\"Package.swift\"".to_owned(),
                ),
                (
                    "link",
                    format!(
                        "<http://{}{path}/Package.swift?swift-version=5.9>; rel=\"alternate\"; filename=\"Package@swift-5.9.swift\"; swift-tools-version=\"5.9\"",
                        self.address
                    ),
                ),
            ],
            MANIFEST,
        );
        self.answer(
            &format!("{path}/Package.swift?swift-version=5.9"),
            &[(
                "content-disposition",
                "attachment; filename=\"Package@swift-5.9.swift\"".to_owned(),
            )],
            VARIANT,
        );
        self.answer(
            &format!("{path}.zip"),
            &[
                ("content-type", "application/zip".to_owned()),
                ("digest", digest(digest_of)),
            ],
            archive,
        );
    }
}

fn sha(data: &[u8]) -> String {
    hex::encode(Sha256::digest(data))
}

fn digest(data: &[u8]) -> String {
    format!("sha-256={}", STANDARD.encode(Sha256::digest(data)))
}

async fn upstream(State(remote): State<Remote>, uri: Uri, headers: HeaderMap) -> Response {
    let mut key = uri.path().to_owned();
    for (name, value) in url::form_urlencoded::parse(uri.query().unwrap_or_default().as_bytes()) {
        key.push_str(&format!("?{name}={value}"));
    }
    let accept = headers
        .get(header::ACCEPT)
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default()
        .to_owned();
    remote.asked.lock().unwrap().push((key.clone(), accept));
    if remote.down.load(Ordering::SeqCst) {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    }
    let found = remote.answers.lock().unwrap().get(&key).cloned();
    let Some((headers, body)) = found else {
        return (StatusCode::NOT_FOUND, "not found").into_response();
    };
    let mut response = body.into_response();
    for (name, value) in headers {
        response.headers_mut().insert(
            HeaderName::from_bytes(name.as_bytes()).unwrap(),
            HeaderValue::from_str(&value).unwrap(),
        );
    }
    response
}

async fn ready() -> (Fixture, Remote) {
    let fixture = Fixture::new().await;
    astrum_blob::bootstrap(fixture.state.db().conn(), fixture.data.path())
        .await
        .unwrap();
    fixture
        .state
        .content()
        .register(Arc::new(astrum_format_swift::Swift));
    astrum_db::setting::put(
        fixture.state.db().conn(),
        SSRF_KEY,
        &SsrfProtection {
            enabled: true,
            allowed_ips: vec!["127.0.0.1".to_owned()],
            allowed_domains: vec![],
        },
    )
    .await
    .unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let remote = Remote {
        address: listener.local_addr().unwrap().to_string(),
        ..Remote::default()
    };
    let app = Router::new().fallback(upstream).with_state(remote.clone());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    proxy(&fixture, "swift-proxy", &remote.address, 0).await;
    (fixture, remote)
}

async fn proxy(fixture: &Fixture, name: &str, address: &str, max_age: u32) {
    create(
        fixture,
        "proxy",
        json!({
            "name": name,
            "online": true,
            "storage": {"blobStoreName": "default", "strictContentTypeValidation": true},
            "proxy": {"remoteUrl": format!("http://{address}"), "contentMaxAge": max_age, "metadataMaxAge": max_age},
            "negativeCache": {"enabled": true, "timeToLive": 1440},
            "httpClient": {"blocked": false, "autoBlock": true},
        }),
    )
    .await;
}

async fn create(fixture: &Fixture, kind: &str, body: Value) {
    let created = fixture
        .call(
            Method::POST,
            &format!("/service/rest/v1/repositories/swift/{kind}"),
            Auth::Admin,
            Some(body),
        )
        .await;
    assert_eq!(created.status, StatusCode::CREATED, "{}", created.text());
}

async fn get(fixture: &Fixture, path: &str, accept: &str) -> Reply {
    fixture
        .send(Method::GET, path, Auth::Admin, None, &[("accept", accept)])
        .await
}

async fn kept(fixture: &Fixture, path: &str) -> bool {
    store::find(fixture.state.db().conn(), "swift-proxy", path)
        .await
        .unwrap()
        .is_some()
}

fn link(reply: &Reply) -> String {
    reply.headers[header::LINK].to_str().unwrap().to_owned()
}

#[tokio::test]
async fn a_proxy_serves_the_remote_registry_under_its_own_address_and_keeps_the_files() {
    let (fixture, remote) = ready().await;
    let archive = b"PK\x03\x04 the source archive of 1.1.1".to_vec();
    remote.listing("mona/LinkedList", &["1.1.1", "1.0.0"]);
    remote.release("mona/LinkedList", "1.1.1", &archive, &archive, &archive);
    remote.answer(
        "/identifiers?url=https://github.com/mona/LinkedList",
        &[],
        json!({"identifiers": ["mona.LinkedList", "not an identifier"]}).to_string(),
    );
    let base = "/repository/swift-proxy/mona/LinkedList";
    let mut answers = Vec::new();

    let releases = get(&fixture, base, JSON).await;
    assert_eq!(releases.status, StatusCode::OK, "{}", releases.text());
    let listed = releases.json()["releases"].clone();
    assert_eq!(
        listed.as_object().unwrap().keys().collect::<Vec<_>>(),
        ["1.0.0", "1.1.1"]
    );
    assert!(
        listed["1.1.1"]["url"]
            .as_str()
            .unwrap()
            .ends_with(&format!("{base}/1.1.1"))
    );
    assert!(link(&releases).contains(&format!("{base}/1.1.1>; rel=\"latest-version\"")));
    assert!(
        link(&releases).ends_with("<https://github.com/mona/LinkedList.git>; rel=\"canonical\"")
    );
    assert_eq!(remote.asked("/mona/LinkedList"), [JSON]);
    answers.push(releases);

    let release = get(&fixture, &format!("{base}/1.1.1"), JSON).await;
    assert_eq!(release.status, StatusCode::OK, "{}", release.text());
    let document = release.json();
    assert_eq!(document["id"], "mona.LinkedList");
    assert_eq!(document["version"], "1.1.1");
    assert_eq!(document["resources"][0]["checksum"], sha(&archive));
    assert_eq!(document["metadata"]["author"]["name"], "Mona");
    assert!(link(&release).contains(&format!("{base}/1.0.0>; rel=\"predecessor-version\"")));
    answers.push(release);

    let manifest = get(&fixture, &format!("{base}/1.1.1/Package.swift"), SWIFT).await;
    assert_eq!(manifest.status, StatusCode::OK, "{}", manifest.text());
    assert_eq!(manifest.text(), MANIFEST);
    assert!(link(&manifest).ends_with(&format!(
        "{base}/1.1.1/Package.swift?swift-version=5.9>; rel=\"alternate\"; filename=\"Package@swift-5.9.swift\"; swift-tools-version=\"5.9\""
    )));
    answers.push(manifest);
    let variant = get(
        &fixture,
        &format!("{base}/1.1.1/Package.swift?swift-version=5.9"),
        SWIFT,
    )
    .await;
    assert_eq!(variant.text(), VARIANT);
    let other = get(
        &fixture,
        &format!("{base}/1.1.1/Package.swift?swift-version=6"),
        SWIFT,
    )
    .await;
    assert_eq!(other.status, StatusCode::SEE_OTHER);
    assert!(
        other.headers[header::LOCATION]
            .to_str()
            .unwrap()
            .ends_with(&format!("{base}/1.1.1/Package.swift"))
    );
    answers.push(other);

    let zip = get(&fixture, &format!("{base}/1.1.1.zip"), ZIP).await;
    assert_eq!(zip.status, StatusCode::OK, "{}", zip.text());
    assert_eq!(zip.body, archive);
    assert_eq!(zip.headers["digest"], digest(&archive).as_str());
    assert_eq!(
        zip.headers["content-disposition"],
        "attachment; filename=\"LinkedList-1.1.1.zip\""
    );
    assert_eq!(remote.asked("/mona/LinkedList/1.1.1.zip"), [ZIP]);
    answers.push(zip);

    let identifiers = get(
        &fixture,
        "/repository/swift-proxy/identifiers?url=https://github.com/mona/LinkedList",
        JSON,
    )
    .await;
    assert_eq!(
        identifiers.json(),
        json!({"identifiers": ["mona.LinkedList"]})
    );
    answers.push(identifiers);
    for answer in &answers {
        let headers = format!("{:?}", answer.headers);
        assert!(
            !answer.text().contains(&remote.address) && !headers.contains(&remote.address),
            "{headers} {}",
            answer.text()
        );
    }

    let refused = publish(&fixture, "swift-proxy", "2.0.0", &source("2.0.0")).await;
    assert_eq!(refused.status, StatusCode::METHOD_NOT_ALLOWED);
    assert_eq!(refused.headers["content-type"], "application/problem+json");

    remote.down.store(true, Ordering::SeqCst);
    let stale = get(&fixture, base, JSON).await;
    assert_eq!(stale.status, StatusCode::OK, "{}", stale.text());
    assert!(stale.json()["releases"]["1.1.1"].is_object());
    let cached = get(&fixture, &format!("{base}/1.1.1.zip"), ZIP).await;
    assert_eq!(cached.status, StatusCode::OK, "{}", cached.text());
    assert_eq!(cached.body, archive);
    assert_eq!(remote.asked("/mona/LinkedList/1.1.1.zip").len(), 1);
    let cached = get(
        &fixture,
        &format!("{base}/1.1.1/Package.swift?swift-version=5.9"),
        SWIFT,
    )
    .await;
    assert_eq!(cached.text(), VARIANT);
    let spelled = get(
        &fixture,
        "/repository/swift-proxy/MONA/linkedlist/1.1.1.zip",
        ZIP,
    )
    .await;
    assert_eq!(spelled.status, StatusCode::OK, "{}", spelled.text());
    assert_eq!(spelled.body, archive);
    assert_eq!(
        spelled.headers["content-disposition"],
        "attachment; filename=\"LinkedList-1.1.1.zip\""
    );
    assert!(!kept(&fixture, "/MONA/linkedlist/1.1.1.zip").await);
}

#[tokio::test]
async fn answers_the_remote_does_not_have_or_that_do_not_match_their_checksum_are_not_kept() {
    let (fixture, remote) = ready().await;
    let base = "/repository/swift-proxy/mona/LinkedList";
    let genuine = b"PK\x03\x04 genuine".to_vec();
    let forged = b"PK\x03\x04 forged".to_vec();
    remote.release("mona/LinkedList", "1.0.0", &genuine, &genuine, &forged);
    remote.release("mona/LinkedList", "1.2.0", &genuine, &forged, &genuine);
    remote.answer("/mona/Broken", &[], "<html>a page</html>");
    remote.answer("/mona/Huge", &[], vec![b' '; 3 * 1024 * 1024]);

    let missing = get(&fixture, &format!("{base}/2.0.0"), JSON).await;
    assert_eq!(missing.status, StatusCode::NOT_FOUND);
    assert_eq!(missing.headers["content-type"], "application/problem+json");
    assert_eq!(
        get(&fixture, &format!("{base}/2.0.0.zip"), ZIP)
            .await
            .status,
        StatusCode::NOT_FOUND
    );
    assert!(!kept(&fixture, "/mona/linkedlist/2.0.0.json").await);

    for name in ["Broken", "Huge"] {
        let refused = get(
            &fixture,
            &format!("/repository/swift-proxy/mona/{name}"),
            JSON,
        )
        .await;
        assert_eq!(refused.status, StatusCode::BAD_GATEWAY, "{name}");
        let key = format!("/mona/{}.json", name.to_lowercase());
        assert!(!kept(&fixture, &key).await, "{name}");
    }

    for version in ["1.0.0", "1.2.0"] {
        let refused = get(&fixture, &format!("{base}/{version}.zip"), ZIP).await;
        assert_eq!(refused.status, StatusCode::BAD_GATEWAY, "{version}");
        assert!(
            refused.text().contains("does not match the checksum"),
            "{}",
            refused.text()
        );
        assert!(!kept(&fixture, &format!("/mona/LinkedList/{version}.zip")).await);
    }

    remote.release("mona/LinkedList", "1.0.0", &genuine, &genuine, &genuine);
    let mended = get(&fixture, &format!("{base}/1.0.0.zip"), ZIP).await;
    assert_eq!(mended.status, StatusCode::OK, "{}", mended.text());
    assert_eq!(mended.body, genuine);
}

#[tokio::test]
async fn a_package_a_hosted_member_holds_is_never_asked_of_the_proxies_of_a_group() {
    let (fixture, remote) = ready().await;
    let shadowed = b"PK\x03\x04 the remote mona.LinkedList 1.1.1".to_vec();
    let other = b"PK\x03\x04 the remote acme.Other 2.0.0".to_vec();
    remote.listing("mona/LinkedList", &["1.1.1"]);
    remote.release("mona/LinkedList", "1.1.1", &shadowed, &shadowed, &shadowed);
    remote.listing("acme/Other", &["2.0.0"]);
    remote.release("acme/Other", "2.0.0", &other, &other, &other);
    remote.answer(
        "/identifiers?url=https://github.com/acme/Other",
        &[],
        json!({"identifiers": ["acme.Other", "mona.LinkedList"]}).to_string(),
    );
    remote.answer(
        "/identifiers?url=https://github.com/mona/LinkedList",
        &[],
        json!({"identifiers": ["acme.Other"]}).to_string(),
    );
    proxy(&fixture, "swift-dead", "127.0.0.1:9", 0).await;
    create(
        &fixture,
        "hosted",
        json!({"name": "swift-hosted", "online": true,
            "storage": {"blobStoreName": "default", "strictContentTypeValidation": true, "writePolicy": "allow"}}),
    )
    .await;
    create(
        &fixture,
        "group",
        json!({"name": "swift-group", "online": true,
            "storage": {"blobStoreName": "default", "strictContentTypeValidation": true},
            "group": {"memberNames": ["swift-hosted", "swift-dead", "swift-proxy"]}}),
    )
    .await;
    let hosted = source("1.0.0");
    let published = publish(&fixture, "swift-hosted", "1.0.0", &hosted).await;
    assert_eq!(
        published.status,
        StatusCode::CREATED,
        "{}",
        published.text()
    );
    let group = "/repository/swift-group";

    let releases = get(&fixture, &format!("{group}/MONA/linkedlist"), JSON).await;
    assert_eq!(releases.status, StatusCode::OK, "{}", releases.text());
    assert_eq!(releases.json()["releases"].as_object().unwrap().len(), 1);
    assert!(releases.json()["releases"]["1.0.0"].is_object());
    for path in [
        "mona/LinkedList/1.1.1",
        "mona/LinkedList/1.1.1.zip",
        "mona/LinkedList/1.1.1/Package.swift",
        "mona/LinkedList/1.1.1/Package.swift?swift-version=5.9",
    ] {
        let hidden = get(&fixture, &format!("{group}/{path}"), JSON).await;
        assert_eq!(hidden.status, StatusCode::NOT_FOUND, "{path}");
    }
    let own = get(&fixture, &format!("{group}/mona/LinkedList/1.0.0.zip"), ZIP).await;
    assert_eq!(own.body, hosted);
    assert!(
        remote
            .asked
            .lock()
            .unwrap()
            .iter()
            .all(|(key, _)| !key.to_lowercase().starts_with("/mona/linkedlist"))
    );

    let releases = get(&fixture, &format!("{group}/acme/Other"), JSON).await;
    assert_eq!(releases.status, StatusCode::OK, "{}", releases.text());
    assert!(
        releases.json()["releases"]["2.0.0"]["url"]
            .as_str()
            .unwrap()
            .ends_with(&format!("{group}/acme/Other/2.0.0"))
    );
    let zip = get(&fixture, &format!("{group}/acme/Other/2.0.0.zip"), ZIP).await;
    assert_eq!(zip.status, StatusCode::OK, "{}", zip.text());
    assert_eq!(zip.body, other);
    for (url, answer) in [
        ("https://github.com/acme/Other", "acme.Other"),
        ("https://github.com/mona/LinkedList", "mona.LinkedList"),
    ] {
        let found = get(&fixture, &format!("{group}/identifiers?url={url}"), JSON).await;
        assert_eq!(found.json(), json!({ "identifiers": [answer] }), "{url}");
    }
    assert!(
        remote
            .asked("/identifiers?url=https://github.com/mona/LinkedList")
            .is_empty()
    );
}

#[tokio::test]
async fn spellings_of_a_package_share_one_fresh_cache_entry() {
    let (fixture, remote) = ready().await;
    proxy(&fixture, "swift-fresh", &remote.address, 60).await;
    remote.listing("mona/LinkedList", &["1.1.1"]);
    for spelling in ["mona/LinkedList", "MONA/linkedlist"] {
        let listed = get(
            &fixture,
            &format!("/repository/swift-fresh/{spelling}"),
            JSON,
        )
        .await;
        assert_eq!(listed.status, StatusCode::OK, "{}", listed.text());
        assert!(
            listed.json()["releases"]["1.1.1"]["url"]
                .as_str()
                .unwrap()
                .ends_with("/repository/swift-fresh/mona/LinkedList/1.1.1")
        );
    }
    assert_eq!(remote.asked("/mona/LinkedList").len(), 1);
    let kept: Vec<String> = store::under(fixture.state.db().conn(), "swift-fresh", "/", 10)
        .await
        .unwrap()
        .into_iter()
        .map(|asset| asset.path)
        .collect();
    assert_eq!(kept, ["/mona/linkedlist.json"]);
}

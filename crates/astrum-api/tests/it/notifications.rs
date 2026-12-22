use crate::support;

use std::sync::{Arc, Mutex};
use std::time::Duration;

use astrum_content::store::{self, ComponentKey, PutAsset};
use astrum_content::transfer::{Conflict, PROMOTED};
use astrum_content::{Ctx, holds};
use astrum_db::system::{BASE_URL_KEY, BaseUrl};
use astrum_notify::{Mail, MailError, MailSender, Timing};
use astrum_security::ssrf::{SSRF_KEY, SsrfProtection};
use axum::Router;
use axum::body::{Body, Bytes};
use axum::extract::State;
use axum::http::{HeaderMap, Method, StatusCode};
use axum::response::IntoResponse;
use axum::routing::post;
use serde_json::{Value, json};
use support::{Auth, Fixture};

const CHANNELS: &str = "/service/rest/internal/ui/notifications";

#[derive(Clone, Default)]
struct Receiver {
    requests: Arc<Mutex<Vec<(HeaderMap, Bytes)>>>,
    failures: Arc<Mutex<Vec<StatusCode>>>,
}

impl Receiver {
    fn taken(&self) -> Vec<(HeaderMap, Value)> {
        self.requests
            .lock()
            .unwrap()
            .drain(..)
            .map(|(headers, body)| (headers, serde_json::from_slice(&body).unwrap()))
            .collect()
    }
}

async fn receive(
    State(receiver): State<Receiver>,
    headers: HeaderMap,
    body: Bytes,
) -> impl IntoResponse {
    let failure = {
        let mut failures = receiver.failures.lock().unwrap();
        (!failures.is_empty()).then(|| failures.remove(0))
    };
    if let Some(status) = failure {
        return (status, [("retry-after", "0")], "try later").into_response();
    }
    receiver.requests.lock().unwrap().push((headers, body));
    (StatusCode::OK, Json(json!({"ok": true}))).into_response()
}

use axum::Json;

async fn start_receiver() -> (String, Receiver) {
    let receiver = Receiver::default();
    let app = Router::new()
        .route("/{*path}", post(receive))
        .with_state(receiver.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (format!("http://{address}"), receiver)
}

async fn ready() -> Fixture {
    let fixture = Fixture::new().await;
    astrum_blob::bootstrap(fixture.state.db().conn(), fixture.data.path())
        .await
        .unwrap();
    fixture
        .state
        .content()
        .register(Arc::new(astrum_format_raw::Raw));
    fixture.state.notifier().set_timing(Timing {
        quiet: Duration::ZERO,
        max_delay: Duration::ZERO,
        backoff: Duration::ZERO,
        attempts: 4,
    });
    fixture
}

async fn allow_loopback(fixture: &Fixture) {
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
}

async fn hosted(fixture: &Fixture, name: &str) {
    let reply = fixture
        .call(
            Method::POST,
            "/service/rest/v1/repositories/raw/hosted",
            Auth::Admin,
            Some(json!({
                "name": name,
                "online": true,
                "storage": {"blobStoreName": "default", "strictContentTypeValidation": false, "writePolicy": "ALLOW"},
                "raw": {"contentDisposition": "ATTACHMENT"}
            })),
        )
        .await;
    assert_eq!(reply.status, StatusCode::CREATED, "{}", reply.text());
}

async fn upload(fixture: &Fixture, path: &str, body: &'static str) {
    let reply = fixture
        .send_body(Method::PUT, path, Auth::Admin, Body::from(body), &[])
        .await;
    assert_eq!(reply.status, StatusCode::CREATED, "{}", reply.text());
}

async fn create(fixture: &Fixture, body: Value) -> Value {
    let reply = fixture
        .call(Method::POST, CHANNELS, Auth::Admin, Some(body))
        .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.text());
    reply.json()
}

fn hook(name: &str, url: &str) -> Value {
    json!({
        "name": name,
        "type": "webhook",
        "secret": url,
        "events": ["published", "updated", "deleted"],
        "signingSecret": "s3cret",
        "authorization": "Bearer abc",
    })
}

async fn deliveries(fixture: &Fixture) -> i64 {
    let (count,): (i64,) = sea_orm::sqlx::query_as("SELECT count(*) FROM notification_delivery")
        .fetch_one(fixture.state.db().conn().get_postgres_connection_pool())
        .await
        .unwrap();
    count
}

#[tokio::test]
async fn channels_are_managed_and_their_secrets_stay_hidden() {
    let fixture = ready().await;
    hosted(&fixture, "files").await;
    let anonymous = fixture.call(Method::GET, CHANNELS, Auth::None, None).await;
    assert_eq!(anonymous.status, StatusCode::UNAUTHORIZED);
    fixture.add_user("viewer", "viewer-pw", &[]).await;
    let forbidden = fixture
        .call(
            Method::POST,
            CHANNELS,
            Auth::Basic("viewer", "viewer-pw"),
            Some(hook("x", "https://hooks.example.com/a")),
        )
        .await;
    assert_eq!(forbidden.status, StatusCode::FORBIDDEN);

    let created = create(&fixture, {
        let mut body = hook("Releases", "https://hooks.example.com/a/b?token=secret");
        body["repositories"] = json!(["files"]);
        body
    })
    .await;
    assert_eq!(created["target"], "hooks.example.com");
    assert_eq!(created["hasSecret"], true);
    assert_eq!(created["hasSigningSecret"], true);
    assert_eq!(created["hasAuthorization"], true);
    assert!(!created.to_string().contains("token=secret"));
    assert!(!created.to_string().contains("s3cret"));
    let id = created["id"].as_str().unwrap().to_owned();

    let duplicate = fixture
        .call(
            Method::POST,
            CHANNELS,
            Auth::Admin,
            Some(hook("RELEASES", "https://hooks.example.com/c")),
        )
        .await;
    assert_eq!(duplicate.status, StatusCode::BAD_REQUEST);
    assert_eq!(duplicate.json()[0]["id"], "name");
    let unknown = fixture
        .call(
            Method::POST,
            CHANNELS,
            Auth::Admin,
            Some({
                let mut body = hook("Other", "https://hooks.example.com/c");
                body["repositories"] = json!(["missing"]);
                body
            }),
        )
        .await;
    assert_eq!(unknown.status, StatusCode::BAD_REQUEST);
    assert_eq!(unknown.json()[0]["id"], "repositories");

    let moved = fixture
        .call(
            Method::PUT,
            &format!("{CHANNELS}/{id}"),
            Auth::Admin,
            Some(json!({"name": "Releases", "type": "webhook", "secret": "https://elsewhere.example.com/x", "events": ["published"]})),
        )
        .await;
    assert_eq!(moved.status, StatusCode::BAD_REQUEST);
    assert_eq!(moved.json()[0]["id"], "authorization");
    let kept = fixture
        .call(
            Method::PUT,
            &format!("{CHANNELS}/{id}"),
            Auth::Admin,
            Some(json!({"name": "Releases", "type": "webhook", "events": ["published"], "enabled": false, "signingSecret": ""})),
        )
        .await;
    assert_eq!(kept.status, StatusCode::OK, "{}", kept.text());
    let kept = kept.json();
    assert_eq!(kept["hasSecret"], true);
    assert_eq!(kept["hasSigningSecret"], false);
    assert_eq!(kept["hasAuthorization"], true);
    assert_eq!(kept["enabled"], false);
    assert_eq!(kept["events"], json!(["published"]));

    let listed = fixture.call(Method::GET, CHANNELS, Auth::Admin, None).await;
    assert_eq!(listed.json().as_array().unwrap().len(), 1);
    let deleted = fixture
        .call(
            Method::DELETE,
            &format!("{CHANNELS}/{id}"),
            Auth::Admin,
            None,
        )
        .await;
    assert_eq!(deleted.status, StatusCode::NO_CONTENT);
    let again = fixture
        .call(
            Method::DELETE,
            &format!("{CHANNELS}/{id}"),
            Auth::Admin,
            None,
        )
        .await;
    assert_eq!(again.status, StatusCode::NOT_FOUND);

    let audit = fixture
        .call(
            Method::GET,
            "/service/rest/internal/audit?domain=system.notifications",
            Auth::Admin,
            None,
        )
        .await
        .json();
    let mut kinds: Vec<_> = audit
        .as_array()
        .unwrap()
        .iter()
        .map(|event| event["type"].as_str().unwrap().to_owned())
        .collect();
    kinds.sort();
    assert_eq!(kinds, ["created", "deleted", "updated"], "{audit}");
    assert!(!audit.to_string().contains("s3cret"));
}

#[tokio::test]
async fn component_changes_reach_a_signed_webhook() {
    let fixture = ready().await;
    allow_loopback(&fixture).await;
    hosted(&fixture, "files").await;
    astrum_db::setting::put(
        fixture.state.db().conn(),
        BASE_URL_KEY,
        &BaseUrl {
            url: "https://repo.example.com/".into(),
            ..BaseUrl::default()
        },
    )
    .await
    .unwrap();
    let (url, receiver) = start_receiver().await;
    create(&fixture, hook("Hook", &format!("{url}/hook"))).await;

    upload(&fixture, "/repository/files/docs/a.txt", "one").await;
    upload(&fixture, "/repository/files/docs/a.txt", "two").await;
    fixture.state.notifier().flush_now().await.unwrap();
    let mut received = receiver.taken();
    assert_eq!(received.len(), 1);
    let (headers, body) = received.remove(0);
    assert_eq!(headers["x-astrum-event"], "component.published");
    assert_eq!(headers["authorization"], "Bearer abc");
    assert_eq!(body["event"], "component.published");
    assert_eq!(
        body["repository"],
        json!({"name": "files", "format": "raw", "type": "hosted"})
    );
    assert_eq!(body["component"]["coordinates"], body["component"]["name"]);
    assert_eq!(body["initiator"], "admin");
    assert!(
        body["url"]
            .as_str()
            .unwrap()
            .starts_with("https://repo.example.com/search/component/raw%3A")
    );
    assert_eq!(
        headers["x-astrum-delivery"],
        body["deliveryId"].as_str().unwrap()
    );
    let raw = serde_json::to_vec(&body).unwrap();
    assert_eq!(
        headers["x-astrum-signature"].to_str().unwrap(),
        astrum_notify::payload::signature("s3cret", &raw)
    );

    let removed = fixture
        .call(
            Method::DELETE,
            "/repository/files/docs/a.txt",
            Auth::Admin,
            None,
        )
        .await;
    assert!(removed.status.is_success(), "{}", removed.status);
    fixture.state.notifier().flush_now().await.unwrap();
    let received = receiver.taken();
    assert_eq!(received.len(), 1);
    assert_eq!(received[0].1["event"], "component.deleted");
    assert_eq!(received[0].1["url"], Value::Null);
    assert_eq!(deliveries(&fixture).await, 0);
}

fn shared() -> ComponentKey {
    ComponentKey {
        namespace: "g".to_owned(),
        name: "lib".to_owned(),
        version: "1".to_owned(),
        ..Default::default()
    }
}

async fn upload_files(ctx: &Ctx, bodies: [&'static str; 3]) {
    for (path, body) in ["/g/a.txt", "/g/b.txt", "/g/c.txt"].into_iter().zip(bodies) {
        store::put(
            ctx,
            PutAsset::hosted(ctx, path).component(shared()),
            astrum_blob::content_of(body.as_bytes()),
        )
        .await
        .unwrap();
    }
}

async fn promote_files(ctx: &Ctx, bodies: [&'static str; 3]) {
    let mut items = Vec::new();
    for (path, body) in ["/g/a.txt", "/g/b.txt", "/g/c.txt"].into_iter().zip(bodies) {
        let blobs = ctx.content.blob_stores().get("default").await.unwrap();
        let written = blobs
            .put(astrum_blob::content_of(body.as_bytes()))
            .await
            .unwrap();
        holds::hold(
            ctx.db(),
            &written.store,
            written.id,
            Duration::from_secs(600),
        )
        .await
        .unwrap();
        items.push((PutAsset::hosted(ctx, path).component(shared()), written));
    }
    store::record_many(ctx, items, Conflict::Replace, PROMOTED)
        .await
        .unwrap();
}

async fn watched(fixture: &Fixture) -> Receiver {
    allow_loopback(fixture).await;
    hosted(fixture, "target").await;
    let (url, receiver) = start_receiver().await;
    let mut channel = hook("Hook", &format!("{url}/hook"));
    channel["events"] = json!(["published", "promoted", "updated", "deleted"]);
    create(fixture, channel).await;
    receiver
}

fn events(received: Vec<(HeaderMap, Value)>) -> Vec<String> {
    received
        .into_iter()
        .map(|(_, body)| body["event"].as_str().unwrap().to_owned())
        .collect()
}

#[tokio::test]
async fn a_promotion_reaches_a_webhook_as_one_promoted_notice_for_a_new_and_an_existing_component()
{
    let fixture = ready().await;
    let receiver = watched(&fixture).await;
    let target = support::repository_ctx(&fixture, "target").await;
    promote_files(&target, ["alpha", "bravo", "charlie"]).await;
    fixture.state.notifier().flush_now().await.unwrap();
    assert_eq!(events(receiver.taken()), ["component.promoted"]);

    promote_files(&target, ["alpha 2", "bravo 2", "charlie 2"]).await;
    fixture.state.notifier().flush_now().await.unwrap();
    assert_eq!(events(receiver.taken()), ["component.promoted"]);
}

#[tokio::test]
async fn a_promoted_component_deleted_in_the_same_window_is_reported_as_deleted() {
    let fixture = ready().await;
    let receiver = watched(&fixture).await;
    let target = support::repository_ctx(&fixture, "target").await;
    upload_files(&target, ["alpha", "bravo", "charlie"]).await;
    fixture.state.notifier().flush_now().await.unwrap();
    assert_eq!(events(receiver.taken()), ["component.published"]);
    promote_files(&target, ["alpha 2", "bravo 2", "charlie 2"]).await;
    let component = store::find(target.db(), "target", "/g/a.txt")
        .await
        .unwrap()
        .unwrap()
        .component_id
        .unwrap();
    assert!(
        store::delete_component(&target.content, component)
            .await
            .unwrap()
    );
    fixture.state.notifier().flush_now().await.unwrap();
    assert_eq!(events(receiver.taken()), ["component.deleted"]);
}

#[tokio::test]
async fn a_replacement_by_hand_still_reaches_a_webhook_as_updated() {
    let fixture = ready().await;
    let receiver = watched(&fixture).await;
    let target = support::repository_ctx(&fixture, "target").await;
    upload_files(&target, ["alpha", "bravo", "charlie"]).await;
    fixture.state.notifier().flush_now().await.unwrap();
    assert_eq!(events(receiver.taken()), ["component.published"]);
    upload_files(&target, ["alpha 2", "bravo 2", "charlie 2"]).await;
    fixture.state.notifier().flush_now().await.unwrap();
    assert_eq!(events(receiver.taken()), ["component.updated"]);
}

#[tokio::test]
async fn failed_deliveries_are_retried_and_wait_for_the_lock() {
    let fixture = ready().await;
    allow_loopback(&fixture).await;
    hosted(&fixture, "files").await;
    let (url, receiver) = start_receiver().await;
    create(&fixture, hook("Hook", &format!("{url}/hook"))).await;
    receiver
        .failures
        .lock()
        .unwrap()
        .push(StatusCode::SERVICE_UNAVAILABLE);

    let pool = fixture
        .state
        .db()
        .conn()
        .get_postgres_connection_pool()
        .clone();
    let mut other = pool.acquire().await.unwrap();
    let key = i64::from_be_bytes(*b"astrntfy");
    sea_orm::sqlx::query("SELECT pg_advisory_lock($1)")
        .bind(key)
        .execute(&mut *other)
        .await
        .unwrap();
    upload(&fixture, "/repository/files/b.txt", "b").await;
    fixture.state.notifier().tick().await.unwrap();
    assert_eq!(deliveries(&fixture).await, 0);
    assert!(receiver.taken().is_empty());
    sea_orm::sqlx::query("SELECT pg_advisory_unlock($1)")
        .bind(key)
        .execute(&mut *other)
        .await
        .unwrap();

    fixture.state.notifier().tick().await.unwrap();
    assert!(receiver.taken().is_empty());
    assert_eq!(deliveries(&fixture).await, 1);
    fixture.state.notifier().tick().await.unwrap();
    assert_eq!(receiver.taken().len(), 1);
    assert_eq!(deliveries(&fixture).await, 0);
}

#[tokio::test]
async fn webhooks_respect_the_ssrf_protection() {
    let fixture = ready().await;
    let (url, receiver) = start_receiver().await;
    let reply = fixture
        .call(
            Method::POST,
            &format!("{CHANNELS}/test"),
            Auth::Admin,
            Some(json!({"type": "slack", "secret": format!("{url}/hook")})),
        )
        .await;
    assert_eq!(reply.status, StatusCode::OK);
    let result = reply.json();
    assert_eq!(result["success"], false);
    assert!(
        result["message"].as_str().unwrap().contains("SSRF"),
        "{result}"
    );
    assert!(!result["message"].as_str().unwrap().contains("/hook"));
    assert!(receiver.taken().is_empty());

    allow_loopback(&fixture).await;
    let reply = fixture
        .call(
            Method::POST,
            &format!("{CHANNELS}/test"),
            Auth::Admin,
            Some(json!({"type": "slack", "secret": format!("{url}/hook"), "language": "en", "name": "Team"})),
        )
        .await
        .json();
    assert_eq!(reply["success"], true, "{reply}");
    let received = receiver.taken();
    assert!(
        received[0].1["text"]
            .as_str()
            .unwrap()
            .starts_with("✅ *Test message from Astrum Repository*\nNotifications of the channel “Team” are set up correctly.")
    );
}

#[tokio::test]
async fn telegram_tests_go_to_the_bot_api() {
    let fixture = ready().await;
    let (url, receiver) = start_receiver().await;
    fixture.state.notifier().set_telegram_api(url);
    let created = create(
        &fixture,
        json!({
            "name": "Chat",
            "type": "telegram",
            "secret": "123456:ABC-def",
            "chatId": "-1001234567890",
            "messageThreadId": 7,
            "events": ["published"],
        }),
    )
    .await;
    assert_eq!(created["target"], "-1001234567890");
    let reply = fixture
        .call(
            Method::POST,
            &format!("{CHANNELS}/{}/test", created["id"].as_str().unwrap()),
            Auth::Admin,
            None,
        )
        .await
        .json();
    assert_eq!(reply["success"], true, "{reply}");
    let received = receiver.taken();
    assert_eq!(received[0].1["chat_id"], "-1001234567890");
    assert_eq!(received[0].1["message_thread_id"], 7);
    assert_eq!(received[0].1["parse_mode"], "HTML");
    assert!(
        received[0].1["text"]
            .as_str()
            .unwrap()
            .starts_with("✅ <b>Тестовое сообщение от Astrum Repository</b>")
    );
}

struct Outbox(Mutex<Vec<Mail>>);

#[async_trait::async_trait]
impl MailSender for Outbox {
    async fn send(&self, mail: Mail) -> Result<(), MailError> {
        self.0.lock().unwrap().push(mail);
        Ok(())
    }
}

#[tokio::test]
async fn email_channels_use_the_mail_sender() {
    let fixture = ready().await;
    hosted(&fixture, "files").await;
    let body = json!({
        "name": "Mail",
        "type": "email",
        "recipients": ["team@example.com"],
        "events": ["published"],
        "language": "en",
    });
    let refused = fixture
        .call(
            Method::POST,
            &format!("{CHANNELS}/test"),
            Auth::Admin,
            Some(body.clone()),
        )
        .await
        .json();
    assert_eq!(refused["success"], false);
    assert!(
        refused["message"]
            .as_str()
            .unwrap()
            .contains("Email is not set up")
    );

    let outbox = Arc::new(Outbox(Mutex::new(Vec::new())));
    fixture.state.notifier().set_mail_sender(outbox.clone());
    create(&fixture, body).await;
    upload(&fixture, "/repository/files/c.txt", "c").await;
    fixture.state.notifier().flush_now().await.unwrap();
    let mails = outbox.0.lock().unwrap().clone();
    assert_eq!(mails.len(), 1);
    assert_eq!(mails[0].to, ["team@example.com"]);
    assert_eq!(mails[0].subject, "Component published: /c.txt");
    assert!(
        mails[0].text.contains("Repository: files · raw"),
        "{}",
        mails[0].text
    );
}

const FOUND: &str = r#"{"policy":"strict","advisory":"GHSA-1","severity":"high"}"#;
const BLOCKED: &str = r#"{"policy":"strict"}"#;

fn slack(name: &str, url: &str, events: &[&str]) -> Value {
    json!({"name": name, "type": "slack", "secret": url, "events": events, "language": "en"})
}

async fn capture(fixture: &Fixture, action: &str, wanted: &str, detail: &str) {
    sea_orm::ConnectionTrait::execute_unprepared(
        fixture.state.db().conn(),
        &format!(
            "SELECT notification_capture_events('{action}', \
               ARRAY(SELECT id FROM component WHERE name LIKE '{wanted}' ORDER BY id), \
               ARRAY(SELECT '{detail}' FROM component WHERE name LIKE '{wanted}' ORDER BY id))"
        ),
    )
    .await
    .unwrap();
}

async fn components(fixture: &Fixture, count: usize) {
    sea_orm::ConnectionTrait::execute_unprepared(
        fixture.state.db().conn(),
        &format!(
            "INSERT INTO component (repository, format, name, version) \
             SELECT 'files', 'raw', 'part-' || g, '1' FROM generate_series(1, {count}) g"
        ),
    )
    .await
    .unwrap();
}

#[tokio::test]
async fn security_events_reach_a_webhook_under_their_own_names() {
    let fixture = ready().await;
    allow_loopback(&fixture).await;
    hosted(&fixture, "files").await;
    components(&fixture, 2).await;
    let (url, receiver) = start_receiver().await;
    let mut body = hook("Hook", &format!("{url}/hook"));
    body["events"] = json!(["vulnerability.found", "policy.blocked"]);
    create(&fixture, body).await;
    let refused = fixture
        .call(
            Method::POST,
            CHANNELS,
            Auth::Admin,
            Some({
                let mut body = hook("Other", &format!("{url}/other"));
                body["events"] = json!(["policy.allowed"]);
                body
            }),
        )
        .await;
    assert_eq!(refused.status, StatusCode::BAD_REQUEST);

    capture(&fixture, "vulnerability.found", "part-1", FOUND).await;
    capture(&fixture, "policy.blocked", "part-2", BLOCKED).await;
    fixture.state.notifier().flush_now().await.unwrap();

    let mut received = receiver.taken();
    received.sort_by_key(|(_, body)| body["event"].as_str().unwrap().to_owned());
    assert_eq!(received.len(), 2);
    assert_eq!(received[0].0["x-astrum-event"], "policy.blocked");
    assert_eq!(received[0].1["policy"], "strict");
    assert_eq!(received[0].1["vulnerability"], Value::Null);
    assert_eq!(received[1].0["x-astrum-event"], "vulnerability.found");
    assert_eq!(
        received[1].1["vulnerability"],
        json!({"advisory": "GHSA-1", "severity": "high"})
    );
    assert_eq!(received[1].1["component"]["name"], "part-1");
}

#[tokio::test]
async fn an_import_that_matches_hundreds_of_components_sends_one_summary_to_a_chat() {
    let fixture = ready().await;
    allow_loopback(&fixture).await;
    hosted(&fixture, "files").await;
    components(&fixture, 600).await;
    let (url, receiver) = start_receiver().await;
    create(
        &fixture,
        slack("Chat", &format!("{url}/chat"), &["vulnerability.found"]),
    )
    .await;

    capture(&fixture, "vulnerability.found", "part-%", FOUND).await;
    fixture.state.notifier().flush_now().await.unwrap();

    let received = receiver.taken();
    assert_eq!(received.len(), 1);
    let text = received[0].1["text"].as_str().unwrap();
    assert!(text.starts_with("📋 *Security notices: 600*"), "{text}");
    assert!(text.contains("…and 580 more"), "{text}");
    assert!(text.lines().count() <= 24, "{text}");
}

#[tokio::test]
async fn the_stale_alert_goes_once_a_day_to_channels_that_listen_for_vulnerabilities() {
    use astrum_notify::alerts::{StaleFeed, alert_stale};
    let fixture = ready().await;
    create(
        &fixture,
        slack(
            "Chat",
            "https://hooks.example.com/chat",
            &["vulnerability.found"],
        ),
    )
    .await;
    create(
        &fixture,
        slack("Quiet", "https://hooks.example.com/quiet", &["published"]),
    )
    .await;
    let db = fixture.state.db().conn();
    let now = chrono::Utc::now();
    let npm = || StaleFeed {
        ecosystem: "npm".to_owned(),
        synced_at: None,
    };

    assert_eq!(alert_stale(db, &[npm()], 7, now).await.unwrap(), 1);
    assert_eq!(deliveries(&fixture).await, 1);
    let text: String = sea_orm::ConnectionTrait::query_one_raw(
        db,
        sea_orm::Statement::from_string(
            sea_orm::DbBackend::Postgres,
            "SELECT event || ' ' || text AS n FROM notification_delivery".to_owned(),
        ),
    )
    .await
    .unwrap()
    .unwrap()
    .try_get("", "n")
    .unwrap();
    assert!(
        text.starts_with("advisories.stale ⚠️ *Vulnerability data is out of date*"),
        "{text}"
    );
    assert!(text.contains("`npm`: has never been synced"), "{text}");

    let later = now + chrono::Duration::hours(2);
    assert_eq!(alert_stale(db, &[npm()], 7, later).await.unwrap(), 0);
    assert_eq!(deliveries(&fixture).await, 1);

    let recovered = now + chrono::Duration::hours(3);
    assert_eq!(alert_stale(db, &[], 7, recovered).await.unwrap(), 0);
    let again = now + chrono::Duration::hours(4);
    assert_eq!(alert_stale(db, &[npm()], 7, again).await.unwrap(), 1);
    assert_eq!(deliveries(&fixture).await, 2);

    let next_day = again + chrono::Duration::hours(25);
    assert_eq!(alert_stale(db, &[npm()], 7, next_day).await.unwrap(), 1);
    assert_eq!(deliveries(&fixture).await, 3);
}

#[tokio::test]
async fn a_stale_alert_whose_state_cannot_be_saved_queues_nothing_so_the_next_run_does_not_repeat_it()
 {
    use astrum_notify::alerts::{StaleFeed, alert_stale};
    let fixture = ready().await;
    create(
        &fixture,
        slack(
            "Chat",
            "https://hooks.example.com/chat",
            &["vulnerability.found"],
        ),
    )
    .await;
    let db = fixture.state.db().conn();
    let feeds = [StaleFeed {
        ecosystem: "npm".to_owned(),
        synced_at: None,
    }];
    sea_orm::ConnectionTrait::execute_unprepared(
        db,
        "CREATE FUNCTION refuse_state() RETURNS trigger LANGUAGE plpgsql AS $$ \
           BEGIN RAISE EXCEPTION 'refused'; END $$; \
         CREATE TRIGGER refuse_state BEFORE INSERT OR UPDATE ON setting \
           FOR EACH ROW EXECUTE FUNCTION refuse_state()",
    )
    .await
    .unwrap();

    assert!(
        alert_stale(db, &feeds, 7, chrono::Utc::now())
            .await
            .is_err()
    );
    assert_eq!(deliveries(&fixture).await, 0);

    sea_orm::ConnectionTrait::execute_unprepared(db, "DROP TRIGGER refuse_state ON setting")
        .await
        .unwrap();
    assert_eq!(
        alert_stale(db, &feeds, 7, chrono::Utc::now())
            .await
            .unwrap(),
        1
    );
    assert_eq!(deliveries(&fixture).await, 1);
}

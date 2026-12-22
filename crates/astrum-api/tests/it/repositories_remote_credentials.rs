use crate::support;
use crate::ui_support;

use axum::http::{Method, StatusCode};
use sea_orm::{ConnectionTrait, DbBackend, Statement};
use serde_json::{Value, json};
use support::{Auth, Fixture};
use ui_support::*;

const WITH_CREDENTIALS: &str = "https://u:secret@example.invalid/";
const WITHOUT_CREDENTIALS: &str = "https://example.invalid/";
const LIST: &str = "/service/rest/v1/repositories";
const SUMMARY: &str = "/service/rest/v1/repositories/mirror";
const UI_LIST: &str = "/service/rest/internal/ui/repositories";
const DOCUMENT: &str = "/service/rest/v1/repositories/raw/proxy/mirror";

struct Shown {
    path: &'static str,
    text: String,
    remote_url: Value,
}

async fn mirror() -> Fixture {
    let fixture = ready().await;
    create(
        &fixture,
        "raw",
        "proxy",
        json!({
            "name": "mirror",
            "online": true,
            "storage": {"blobStoreName": "default", "strictContentTypeValidation": false},
            "proxy": {"remoteUrl": WITH_CREDENTIALS, "contentMaxAge": 1440, "metadataMaxAge": 1440},
            "negativeCache": {"enabled": false, "timeToLive": 1},
            "httpClient": {"blocked": true, "autoBlock": false},
            "raw": {"contentDisposition": "INLINE"}
        }),
    )
    .await;
    user_with(
        &fixture,
        "reader",
        &[
            "as-repository-view-raw-mirror-browse",
            "as-repository-view-raw-mirror-read",
        ],
    )
    .await;
    user_with(
        &fixture,
        "editor",
        &[
            "as-repository-admin-raw-mirror-edit",
            "as-repository-view-raw-mirror-browse",
            "as-repository-view-raw-mirror-read",
        ],
    )
    .await;
    anonymous(&fixture, true).await;
    fixture
}

fn auth(who: &str) -> Auth<'_> {
    match who {
        "admin" => Auth::Admin,
        "anonymous" => Auth::None,
        name => user(name),
    }
}

fn mirror_of(list: &Value) -> &Value {
    list.as_array()
        .unwrap_or_else(|| panic!("not a list: {list}"))
        .iter()
        .find(|item| item["name"] == "mirror")
        .unwrap_or_else(|| panic!("mirror is missing from {list}"))
}

async fn shown(fixture: &Fixture, who: &str) -> Vec<Shown> {
    let mut answers = Vec::new();
    for path in [LIST, SUMMARY, UI_LIST] {
        let reply = get(fixture, path, auth(who)).await;
        assert_eq!(
            reply.status,
            StatusCode::OK,
            "{who} {path}: {}",
            reply.text()
        );
        let body = reply.json();
        let remote_url = match path {
            SUMMARY => body["attributes"]["proxy"]["remoteUrl"].clone(),
            LIST => mirror_of(&body)["attributes"]["proxy"]["remoteUrl"].clone(),
            _ => mirror_of(&body)["remoteUrl"].clone(),
        };
        answers.push(Shown {
            path,
            text: reply.text(),
            remote_url,
        });
    }
    answers
}

fn assert_no_credentials(answers: &[Shown], who: &str) {
    for answer in answers {
        for secret in ["secret", "u:"] {
            assert!(
                !answer.text.contains(secret),
                "{who} sees {secret} at {}: {}",
                answer.path,
                answer.text
            );
        }
    }
}

#[tokio::test]
async fn readers_see_the_remote_url_without_credentials() {
    let fixture = mirror().await;
    for (who, refused) in [
        ("reader", StatusCode::FORBIDDEN),
        ("editor", StatusCode::FORBIDDEN),
        ("anonymous", StatusCode::UNAUTHORIZED),
    ] {
        let answers = shown(&fixture, who).await;
        assert_no_credentials(&answers, who);
        for answer in &answers {
            assert_eq!(
                answer.remote_url, WITHOUT_CREDENTIALS,
                "{who} {}",
                answer.path
            );
        }
        assert_eq!(
            get(&fixture, DOCUMENT, auth(who)).await.status,
            refused,
            "{who}"
        );
    }
}

#[tokio::test]
async fn repository_administrators_see_the_whole_remote_url() {
    let fixture = mirror().await;
    user_with(
        &fixture,
        "configurer",
        &["as-repository-admin-raw-mirror-read"],
    )
    .await;
    for who in ["admin", "configurer"] {
        for answer in shown(&fixture, who).await {
            assert_eq!(answer.remote_url, WITH_CREDENTIALS, "{who} {}", answer.path);
        }
        let document = get(&fixture, DOCUMENT, auth(who)).await;
        assert_eq!(
            document.status,
            StatusCode::OK,
            "{who}: {}",
            document.text()
        );
        assert_eq!(document.json()["proxy"]["remoteUrl"], WITH_CREDENTIALS);
    }
}

#[tokio::test]
async fn saving_unchanged_settings_keeps_the_credentials_of_the_remote() {
    let fixture = mirror().await;
    let document = get(&fixture, DOCUMENT, Auth::Admin).await.json();
    let saved = fixture
        .call(Method::PUT, DOCUMENT, Auth::Admin, Some(document.clone()))
        .await;
    assert_eq!(saved.status, StatusCode::NO_CONTENT, "{}", saved.text());
    assert_eq!(
        get(&fixture, DOCUMENT, Auth::Admin).await.json()["proxy"]["remoteUrl"],
        WITH_CREDENTIALS
    );
    let mut masked = document;
    masked["proxy"]["remoteUrl"] = json!(WITHOUT_CREDENTIALS);
    let refused = fixture
        .call(Method::PUT, DOCUMENT, user("reader"), Some(masked))
        .await;
    assert_eq!(refused.status, StatusCode::FORBIDDEN, "{}", refused.text());
    assert_eq!(
        get(&fixture, DOCUMENT, Auth::Admin).await.json()["proxy"]["remoteUrl"],
        WITH_CREDENTIALS
    );
}

#[tokio::test]
async fn readers_never_see_a_remote_url_that_cannot_be_parsed() {
    let fixture = mirror().await;
    for stored in ["//u:secret@example.invalid/", "u:secret@example.invalid"] {
        fixture
            .state
            .db()
            .conn()
            .execute_raw(Statement::from_sql_and_values(
                DbBackend::Postgres,
                "UPDATE repository SET attributes = jsonb_set(attributes, '{proxy,remoteUrl}', to_jsonb($1::text)) WHERE name = 'mirror'",
                [stored.into()],
            ))
            .await
            .unwrap();
        for who in ["reader", "anonymous"] {
            let answers = shown(&fixture, who).await;
            assert_no_credentials(&answers, who);
            for answer in &answers {
                assert_eq!(
                    answer.remote_url,
                    Value::Null,
                    "{who} {stored} {}",
                    answer.path
                );
            }
        }
    }
}

use std::collections::HashMap;
use std::convert::Infallible;

use astrum_content::usage::Usage;
use astrum_db::audit::Event;
use astrum_db::entity::repository_usage_day;
use astrum_repo::{Problem, Repository, RepositoryType, Request, Spec, WriteError, Writer, store};
use astrum_security::Subject;
use axum::extract::{FromRequestParts, Path, Query, State};
use axum::http::request::Parts;
use axum::http::{HeaderMap, StatusCode, Uri, header};
use axum::routing::{get, post};
use axum::{Json, Router};
use chrono::{Days, NaiveDate, Utc};
use sea_orm::{
    ColumnTrait, DbBackend, EntityTrait, FromQueryResult, QueryFilter, QueryOrder, Statement,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::error::{ApiError, FieldError};
use crate::routes::customers;
use crate::{AppState, Caller};

pub const REPOSITORIES: &str = "/service/rest/v1/repositories";
pub const REPOSITORY_SETTINGS: &str = "/service/rest/v1/repositorySettings";
pub const AUDIT_DOMAIN: &str = "repository";
pub const HISTORY_DEFAULT_DAYS: i64 = 90;
pub const HISTORY_MAX_DAYS: i64 = 730;
const POLICY_ATTACHED: &str = "policy";

pub fn routes() -> Router<AppState> {
    Router::new()
        .route(REPOSITORIES, get(list))
        .route(
            "/service/rest/v1/repositories/{name}",
            get(summary).delete(remove),
        )
        .route(
            "/service/rest/v1/repositories/{name}/usage/history",
            get(usage_history),
        )
        .route(
            "/service/rest/v1/repositories/{format}/{kind}",
            post(create),
        )
        .route("/service/rest/v1/repositories/{name}/usage", get(usage))
        .route(
            "/service/rest/v1/repositories/{name}/invalidate-cache",
            post(invalidate_cache),
        )
        .route(
            "/service/rest/v1/repositories/{name}/rebuild-index",
            post(rebuild_index),
        )
        .route(
            "/service/rest/v1/repositories/{format}/{kind}/{name}",
            get(read).put(update),
        )
        .route(REPOSITORY_SETTINGS, get(settings))
}

async fn list(
    State(state): State<AppState>,
    caller: Caller,
    base: BaseUrl,
) -> Result<Json<Vec<Value>>, ApiError> {
    let subject = signed(&caller)?;
    let repositories: Vec<Repository> = store::list(state.db().conn())
        .await?
        .into_iter()
        .filter(|repository| visible(subject, repository))
        .collect();
    let sizes = sizes(&state, &repositories).await?;
    Ok(Json(
        repositories
            .iter()
            .map(|repository| {
                let mut summary = shown_summary(subject, repository, &base.0);
                summary["size"] = json!(sizes.get(&repository.name).copied().unwrap_or(0));
                summary
            })
            .collect(),
    ))
}

#[derive(FromQueryResult)]
struct Size {
    repository: String,
    bytes: i64,
}

async fn sizes(
    state: &AppState,
    repositories: &[Repository],
) -> Result<HashMap<String, i64>, ApiError> {
    if repositories.is_empty() {
        return Ok(HashMap::new());
    }
    let names: Vec<String> = repositories
        .iter()
        .map(|repository| repository.name.clone())
        .collect();
    let statement = Statement::from_sql_and_values(
        DbBackend::Postgres,
        "SELECT repository, coalesce(sum(size), 0)::bigint AS bytes FROM asset \
         WHERE repository = ANY($1) GROUP BY repository",
        [names.into()],
    );
    Ok(Size::find_by_statement(statement)
        .all(state.db().conn())
        .await?
        .into_iter()
        .map(|size| (size.repository, size.bytes))
        .collect())
}

async fn settings(
    State(state): State<AppState>,
    caller: Caller,
    base: BaseUrl,
) -> Result<Json<Vec<Value>>, ApiError> {
    let subject = signed(&caller)?;
    let repositories = store::list(state.db().conn()).await?;
    Ok(Json(
        repositories
            .iter()
            .filter(|repository| subject.is_permitted(&admin(repository, "read")))
            .map(|repository| repository.document(&base.0))
            .collect(),
    ))
}

async fn summary(
    State(state): State<AppState>,
    caller: Caller,
    base: BaseUrl,
    Path(name): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let repository = readable(&state, &caller, &name).await?;
    Ok(Json(shown_summary(signed(&caller)?, &repository, &base.0)))
}

fn shown_summary(subject: &Subject, repository: &Repository, base_url: &str) -> Value {
    if remote_url(repository).is_none() || subject.is_permitted(&admin(repository, "read")) {
        return repository.summary(base_url);
    }
    let mut shown = repository.clone();
    if let Some(proxy) = shown.attributes.proxy.as_mut() {
        proxy.remote_url = proxy.remote_url.as_deref().and_then(without_userinfo);
    }
    shown.summary(base_url)
}

pub fn shown_remote_url(repository: &Repository, administers: bool) -> Option<String> {
    let address = remote_url(repository)?;
    match administers {
        true => Some(address.to_owned()),
        false => without_userinfo(address),
    }
}

fn without_userinfo(address: &str) -> Option<String> {
    let mut url = url::Url::parse(address).ok()?;
    if !matches!(url.scheme(), "http" | "https") || url.host_str().is_none_or(str::is_empty) {
        return None;
    }
    url.set_username("").ok()?;
    url.set_password(None).ok()?;
    Some(url.into())
}

async fn usage(
    State(state): State<AppState>,
    caller: Caller,
    Path(name): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let repository = readable(&state, &caller, &name).await?;
    let counted = astrum_content::usage::current(state.db().conn(), &repository.name)
        .await
        .map_err(ApiError::internal)?
        .unwrap_or(Usage {
            assets: 0,
            bytes: 0,
        });
    let quota = repository
        .attributes
        .storage
        .as_ref()
        .and_then(|storage| storage.quota.clone());
    let percent_used = quota
        .as_ref()
        .and_then(|quota| quota.limit_bytes)
        .filter(|limit| *limit > 0)
        .map(|limit| percent_used(counted.bytes, limit));
    Ok(Json(json!({
        "assets": counted.assets,
        "bytes": counted.bytes,
        "quota": quota,
        "percentUsed": percent_used,
    })))
}

fn percent_used(bytes: i64, limit: i64) -> f64 {
    (bytes as f64 / limit as f64 * 1000.0).round() / 10.0
}

async fn readable(state: &AppState, caller: &Caller, name: &str) -> Result<Repository, ApiError> {
    let subject = signed(caller)?;
    let repository = existing(state, name).await?;
    if !visible(subject, &repository) {
        return Err(denied(subject));
    }
    Ok(repository)
}

#[derive(Deserialize)]
struct HistoryQuery {
    days: Option<String>,
}

#[derive(Serialize)]
struct HistoryPoint {
    day: String,
    components: i64,
    assets: i64,
    bytes: i64,
    downloads: i64,
}

async fn usage_history(
    State(state): State<AppState>,
    caller: Caller,
    Path(name): Path<String>,
    Query(query): Query<HistoryQuery>,
) -> Result<Json<Vec<HistoryPoint>>, ApiError> {
    let subject = signed(&caller)?;
    let repository = existing(&state, &name).await?;
    if !visible(subject, &repository) {
        return Err(denied(subject));
    }
    let days = history_days(query.days.as_deref(), HISTORY_DEFAULT_DAYS)?;
    let rows = repository_usage_day::Entity::find()
        .filter(repository_usage_day::Column::Repository.eq(repository.name.clone()))
        .filter(repository_usage_day::Column::Day.gte(history_from(days)))
        .order_by_asc(repository_usage_day::Column::Day)
        .all(state.db().conn())
        .await?;
    Ok(Json(
        rows.into_iter()
            .map(|row| HistoryPoint {
                day: row.day.to_string(),
                components: row.components,
                assets: row.assets,
                bytes: row.bytes,
                downloads: row.downloads,
            })
            .collect(),
    ))
}

pub fn history_days(value: Option<&str>, default: i64) -> Result<i64, ApiError> {
    let Some(value) = value else {
        return Ok(default);
    };
    match value.parse::<i64>() {
        Ok(days) if (1..=HISTORY_MAX_DAYS).contains(&days) => Ok(days),
        _ => Err(ApiError::invalid(
            "days",
            format!("must be a whole number from 1 to {HISTORY_MAX_DAYS}"),
        )),
    }
}

pub fn history_from(days: i64) -> NaiveDate {
    let today = Utc::now().date_naive();
    today
        .checked_sub_days(Days::new(u64::try_from(days - 1).unwrap_or_default()))
        .unwrap_or(today)
}

async fn read(
    State(state): State<AppState>,
    caller: Caller,
    base: BaseUrl,
    Path((format, kind, name)): Path<(String, String, String)>,
) -> Result<Json<Value>, ApiError> {
    let subject = signed(&caller)?;
    let spec = spec(&format, &kind)?;
    let repository = store::find(state.db().conn(), &name)
        .await?
        .filter(|repository| repository.spec() == spec)
        .ok_or_else(|| missing(&name))?;
    if !subject.is_permitted(&admin(&repository, "read")) {
        return Err(hidden_or_denied(subject, &repository));
    }
    Ok(Json(repository.document(&base.0)))
}

#[derive(serde::Deserialize)]
struct Incoming {
    #[serde(default, rename = "routingRule")]
    routing_rule: Option<String>,
    #[serde(flatten)]
    request: Request,
}

impl Incoming {
    fn into_request(self) -> Request {
        let mut request = self.request;
        if request.attributes.routing_rule_name.is_none() {
            request.attributes.routing_rule_name = self.routing_rule;
        }
        request
    }
}

async fn create(
    State(state): State<AppState>,
    caller: Caller,
    Path((format, kind)): Path<(String, String)>,
    headers: HeaderMap,
    uri: Uri,
    body: Result<crate::Json<Incoming>, ApiError>,
) -> Result<StatusCode, ApiError> {
    let subject = signed(&caller)?;
    let spec = spec(&format, &kind)?;
    let request = body?.0.into_request();
    let seal = |plain: &str| state.secrets().seal(plain);
    let repository = Repository::prepare(spec, request, None, &seal).map_err(invalid)?;
    foreign_domain(&repository, &headers, &uri)?;
    require(
        subject,
        &permission(spec.format.id, &repository.name, "add"),
    )?;
    check_remote(&state, &repository, None).await?;
    let created = Writer::begin(state.db().conn())
        .await?
        .reserving(state.application_port())
        .create(repository)
        .await?;
    changed(&state, &caller, "created", &created).await
}

async fn update(
    State(state): State<AppState>,
    caller: Caller,
    Path((format, kind, name)): Path<(String, String, String)>,
    headers: HeaderMap,
    uri: Uri,
    body: Result<crate::Json<Incoming>, ApiError>,
) -> Result<StatusCode, ApiError> {
    let subject = signed(&caller)?;
    let spec = spec(&format, &kind)?;
    let request = body?.0.into_request();
    let writer = Writer::begin(state.db().conn())
        .await?
        .reserving(state.application_port());
    let existing = writer.find(&name).cloned().ok_or_else(|| missing(&name))?;
    require(subject, &admin(&existing, "edit"))?;
    store::unchanged(&existing, spec, request.name.as_deref())?;
    let seal = |plain: &str| state.secrets().seal(plain);
    let repository = Repository::prepare(spec, request, Some(&existing), &seal).map_err(invalid)?;
    foreign_domain(&repository, &headers, &uri)?;
    check_remote(&state, &repository, Some(&existing)).await?;
    let updated = writer.update(&existing.name, repository).await?;
    state.content().forget_repository(&updated.name);
    if updated.policy_name().is_some() && updated.policy_name() != existing.policy_name() {
        super::scan::enqueue_detached(&state, &updated.name, POLICY_ATTACHED);
    }
    changed(&state, &caller, "updated", &updated).await
}

async fn remove(
    State(state): State<AppState>,
    caller: Caller,
    Path(name): Path<String>,
) -> Result<StatusCode, ApiError> {
    let subject = signed(&caller)?;
    let writer = Writer::begin(state.db().conn()).await?;
    let existing = writer.find(&name).cloned().ok_or_else(|| missing(&name))?;
    if !subject.is_permitted(&admin(&existing, "delete")) {
        return Err(hidden_or_denied(subject, &existing));
    }
    let blobs = astrum_content::store::blobs_of_repository(state.db().conn(), &existing.name)
        .await
        .map_err(ApiError::internal)?;
    let deleted = writer.delete(&existing.name).await?;
    state.content().forget_repository(&deleted.repository.name);
    state.content().purge_blobs(blobs).await;
    customers::audit_released_tokens(&state, &caller, &deleted.repository.name, &deleted.tokens)
        .await;
    changed(&state, &caller, "deleted", &deleted.repository).await
}

async fn invalidate_cache(
    State(state): State<AppState>,
    caller: Caller,
    Path(name): Path<String>,
) -> Result<StatusCode, ApiError> {
    maintain(
        &state,
        &caller,
        &name,
        &[RepositoryType::Proxy, RepositoryType::Group],
        "the cache can be invalidated only for proxy and group repositories",
    )
    .await
}

async fn rebuild_index(
    State(state): State<AppState>,
    caller: Caller,
    Path(name): Path<String>,
) -> Result<StatusCode, ApiError> {
    maintain(
        &state,
        &caller,
        &name,
        &[RepositoryType::Hosted, RepositoryType::Proxy],
        "the search index can be rebuilt only for hosted and proxy repositories",
    )
    .await
}

async fn maintain(
    state: &AppState,
    caller: &Caller,
    name: &str,
    kinds: &[RepositoryType],
    refusal: &str,
) -> Result<StatusCode, ApiError> {
    let subject = signed(caller)?;
    let repository = existing(state, name).await?;
    require(subject, &admin(&repository, "edit"))?;
    if !kinds.contains(&repository.kind) {
        return Err(ApiError::BadRequest(refusal.to_owned()));
    }
    if repository.kind != RepositoryType::Hosted {
        astrum_content::store::mark_stale(state.db().conn(), &repository.name)
            .await
            .map_err(ApiError::internal)?;
        state.content().forget_repository(&repository.name);
    }
    tracing::info!(repository = %repository.name, "cached content marked for revalidation");
    Ok(StatusCode::NO_CONTENT)
}

async fn changed(
    state: &AppState,
    caller: &Caller,
    kind: &str,
    repository: &Repository,
) -> Result<StatusCode, ApiError> {
    state.security().changed().await?;
    state.repository_changes().notify_one();
    state.forget_domains();
    let event = Event::new(AUDIT_DOMAIN, kind, &repository.name).with(json!({
        "format": repository.format.id,
        "type": repository.kind.as_str(),
    }));
    state.audit(caller, event).await;
    Ok(match kind {
        "created" => StatusCode::CREATED,
        _ => StatusCode::NO_CONTENT,
    })
}

async fn existing(state: &AppState, name: &str) -> Result<Repository, ApiError> {
    store::find(state.db().conn(), name)
        .await?
        .ok_or_else(|| missing(name))
}

fn spec(format: &str, kind: &str) -> Result<Spec, ApiError> {
    Spec::from_api(format, kind).ok_or_else(|| {
        ApiError::not_found(format!(
            "there are no {kind} repositories of the format \"{format}\""
        ))
    })
}

fn missing(name: &str) -> ApiError {
    ApiError::not_found(format!("the repository \"{name}\" does not exist"))
}

fn signed(caller: &Caller) -> Result<&Subject, ApiError> {
    caller.subject().ok_or(ApiError::Unauthorized)
}

fn denied(subject: &Subject) -> ApiError {
    match subject.anonymous {
        true => ApiError::Unauthorized,
        false => ApiError::forbidden(),
    }
}

fn hidden_or_denied(subject: &Subject, repository: &Repository) -> ApiError {
    match visible(subject, repository) {
        true => denied(subject),
        false => missing(&repository.name),
    }
}

fn require(subject: &Subject, permission: &str) -> Result<(), ApiError> {
    match subject.is_permitted(permission) {
        true => Ok(()),
        false => Err(denied(subject)),
    }
}

fn permission(format: &str, name: &str, action: &str) -> String {
    format!("astrum:repository-admin:{format}:{name}:{action}")
}

fn admin(repository: &Repository, action: &str) -> String {
    permission(repository.format.id, &repository.name, action)
}

fn visible(subject: &Subject, repository: &Repository) -> bool {
    let view = |action: &str| {
        format!(
            "astrum:repository-view:{}:{}:{action}",
            repository.format.id, repository.name
        )
    };
    subject.is_permitted(&view("browse"))
        || subject.is_permitted(&view("read"))
        || subject.is_permitted(&admin(repository, "read"))
}

fn remote_url(repository: &Repository) -> Option<&str> {
    repository
        .attributes
        .proxy
        .as_ref()
        .and_then(|proxy| proxy.remote_url.as_deref())
}

async fn check_remote(
    state: &AppState,
    repository: &Repository,
    stored: Option<&Repository>,
) -> Result<(), ApiError> {
    let Some(address) = remote_url(repository) else {
        return Ok(());
    };
    if stored.and_then(remote_url) == Some(address) {
        return Ok(());
    }
    match crate::routes::security::refused_destination(state, address).await? {
        Some(message) => Err(ApiError::invalid(
            "PARAMETER remoteUrl",
            format!("Proxy URL blocked: {message}"),
        )),
        None => Ok(()),
    }
}

fn foreign_domain(repository: &Repository, headers: &HeaderMap, uri: &Uri) -> Result<(), ApiError> {
    let Some((host, _)) = repository.domain() else {
        return Ok(());
    };
    let base = base_url(headers, uri);
    let configured = base
        .split_once("://")
        .map(|(_, rest)| rest.split('/').next().unwrap_or_default())
        .map(crate::domains::bare_host);
    let requested = headers
        .get(header::HOST)
        .and_then(|value| value.to_str().ok())
        .map(crate::domains::bare_host);
    if configured.as_deref() == Some(host) || requested.as_deref() == Some(host) {
        return Err(invalid(vec![Problem::new(
            "domainHost",
            format!("{host} is the address of this server, not a domain of its own"),
        )]));
    }
    Ok(())
}

fn invalid(problems: Vec<Problem>) -> ApiError {
    ApiError::Invalid(
        problems
            .into_iter()
            .map(|problem| FieldError {
                id: problem.id,
                message: problem.message,
            })
            .collect(),
    )
}

impl From<astrum_repo::Error> for ApiError {
    fn from(error: astrum_repo::Error) -> Self {
        ApiError::internal(error)
    }
}

impl From<WriteError> for ApiError {
    fn from(error: WriteError) -> Self {
        match error {
            WriteError::Invalid(problems) => invalid(problems),
            WriteError::Refused(message) => ApiError::BadRequest(message),
            WriteError::NotFound(name) => missing(&name),
            WriteError::Store(error) => error.into(),
        }
    }
}

pub struct BaseUrl(pub String);

impl<S: Send + Sync> FromRequestParts<S> for BaseUrl {
    type Rejection = Infallible;

    async fn from_request_parts(parts: &mut Parts, _state: &S) -> Result<Self, Self::Rejection> {
        Ok(BaseUrl(base_url(&parts.headers, &parts.uri)))
    }
}

pub fn base_url(headers: &HeaderMap, uri: &Uri) -> String {
    if let Some(configured) = crate::base_url::configured() {
        return configured;
    }
    let first = |name: &str| {
        headers
            .get(name)
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.split(',').next())
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_owned)
    };
    let scheme = first("x-forwarded-proto")
        .map(|scheme| scheme.to_ascii_lowercase())
        .filter(|scheme| scheme == "http" || scheme == "https")
        .or_else(|| uri.scheme_str().map(str::to_owned))
        .unwrap_or_else(|| "http".to_owned());
    let host = first("x-forwarded-host")
        .filter(|host| plain_host(host))
        .or_else(|| first(header::HOST.as_str()).filter(|host| plain_host(host)))
        .or_else(|| uri.authority().map(|authority| authority.to_string()))
        .unwrap_or_else(|| "localhost".to_owned());
    format!("{scheme}://{host}")
}

fn plain_host(host: &str) -> bool {
    host.chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '.' | ':' | '[' | ']' | '_'))
}

#[cfg(test)]
mod tests {
    use axum::http::HeaderValue;

    use super::*;

    fn headers(pairs: &[(&'static str, &'static str)]) -> HeaderMap {
        let mut headers = HeaderMap::new();
        for (name, value) in pairs {
            headers.insert(*name, HeaderValue::from_static(value));
        }
        headers
    }

    #[test]
    fn the_base_url_comes_from_the_request() {
        let uri: Uri = "/service/rest/v1/repositories".parse().unwrap();
        assert_eq!(base_url(&HeaderMap::new(), &uri), "http://localhost");
        assert_eq!(
            base_url(&headers(&[("host", "repo.example.org:8081")]), &uri),
            "http://repo.example.org:8081"
        );
        assert_eq!(
            base_url(
                &headers(&[
                    ("host", "10.0.0.5:8081"),
                    ("x-forwarded-proto", "HTTPS"),
                    ("x-forwarded-host", "astrum.example.org, proxy.internal")
                ]),
                &uri
            ),
            "https://astrum.example.org"
        );
        assert_eq!(
            base_url(
                &headers(&[
                    ("host", "repo.example.org"),
                    ("x-forwarded-proto", "gopher"),
                    ("x-forwarded-host", "evil.example/<script>")
                ]),
                &uri
            ),
            "http://repo.example.org"
        );
        let absolute: Uri = "https://direct.example.org/service/rest".parse().unwrap();
        assert_eq!(
            base_url(&HeaderMap::new(), &absolute),
            "https://direct.example.org"
        );
    }

    #[test]
    fn remote_urls_lose_their_credentials_and_unreadable_ones_vanish() {
        for (stored, shown) in [
            (
                "https://u:secret@example.invalid:8443/m2/?a=1",
                "https://example.invalid:8443/m2/?a=1",
            ),
            (
                "https://reader@example.invalid/",
                "https://example.invalid/",
            ),
            ("http://:secret@example.invalid", "http://example.invalid/"),
            (
                "https://a@b:secret@example.invalid/x",
                "https://example.invalid/x",
            ),
            (
                "https://repo1.maven.org/maven2/",
                "https://repo1.maven.org/maven2/",
            ),
        ] {
            assert_eq!(without_userinfo(stored).as_deref(), Some(shown), "{stored}");
        }
        for stored in [
            "not a url u:secret",
            "u:secret@example.invalid",
            "mailto:u:secret@example.invalid",
            "ftp://u:secret@example.invalid/",
            "file:///u:secret",
            "",
        ] {
            assert_eq!(without_userinfo(stored), None, "{stored}");
        }
    }
}

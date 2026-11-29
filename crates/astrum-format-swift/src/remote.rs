use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::future::Future;
use std::io;
use std::sync::{Arc, LazyLock, Mutex, Weak};

use astrum_blob::ContentStream;
use astrum_content::proxy::{self, Origin};
use astrum_content::store::{self, ComponentKey, PutAsset};
use astrum_content::{Asset, ContentError, Ctx, Freshness};
use axum::http::{HeaderMap, StatusCode, header};
use base64::Engine;
use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use futures_util::{StreamExt, TryStreamExt};
use serde_json::{Map, Value, json};

use crate::paths::{Package, valid_name, valid_scope, valid_version};
use crate::{ARCHIVE, ID, MANIFEST_KIND, MAX_ARCHIVE, MAX_PART, archive, sort_descending};

pub const LISTING_KIND: &str = "LISTING";
pub const RELEASE_KIND: &str = "RELEASE";
pub const IDENTIFIERS_KIND: &str = "IDENTIFIERS";

const JSON_ACCEPT: &str = "application/vnd.swift.registry.v1+json";
const SWIFT_ACCEPT: &str = "application/vnd.swift.registry.v1+swift";
const ZIP_ACCEPT: &str = "application/vnd.swift.registry.v1+zip";
const JSON_TYPE: &str = "application/json";
const MAX_LISTING: usize = 2 * 1024 * 1024;
const MAX_RELEASE: usize = 2 * MAX_PART;
const MAX_LOOKUP_ANSWER: usize = 64 * 1024;
const MAX_LOOKUP: usize = 1024;
const MAX_VERSIONS: usize = 10_000;
const MAX_VERSION: usize = 128;
const MAX_IDENTIFIERS: usize = 100;
const MAX_URLS: usize = 16;
const MAX_URL: usize = 2 * 1024;
const MAX_SIGNATURE: usize = 64 * 1024;
const MAX_ALTERNATES: usize = 64;
const MAX_SIGNATURE_FORMAT: usize = 64;
const IDENTIFIERS_PREFIX: &str = "/-identifiers/";

type Flights = Mutex<HashMap<String, Weak<tokio::sync::Mutex<()>>>>;

static FLIGHTS: LazyLock<Flights> = LazyLock::new(Flights::default);

fn flight(key: String) -> Arc<tokio::sync::Mutex<()>> {
    let mut held = FLIGHTS.lock().expect("the flight lock is never poisoned");
    if let Some(existing) = held.get(&key).and_then(Weak::upgrade) {
        return existing;
    }
    held.retain(|_, weak| weak.strong_count() > 0);
    let fresh = Arc::new(tokio::sync::Mutex::new(()));
    held.insert(key, Arc::downgrade(&fresh));
    fresh
}

fn bad_gateway(message: impl Into<String>) -> ContentError {
    ContentError::BadGateway(message.into())
}

fn component_key(package: &Package, swift: &Value) -> ComponentKey {
    ComponentKey {
        namespace: package.scope.clone(),
        name: package.name.clone(),
        version: package.version.clone().unwrap_or_default(),
        kind: String::new(),
        attributes: json!({ ID: swift }),
    }
}

async fn read(ctx: &Ctx, asset: &Asset, limit: usize) -> Result<Vec<u8>, ContentError> {
    let store = ctx.content.blob_stores().get(&asset.blob_store).await?;
    let Some(content) = store.read(asset.blob_id.into()).await? else {
        return Err(ContentError::internal(io::Error::other(
            "a blob of the repository is missing",
        )));
    };
    let mut body = Vec::with_capacity((asset.size.max(0) as usize).min(limit));
    let mut stream = content.stream;
    while let Some(chunk) = stream.try_next().await.map_err(ContentError::internal)? {
        if body.len() + chunk.len() > limit {
            return Err(bad_gateway(format!(
                "{} is larger than {limit} bytes",
                asset.path
            )));
        }
        body.extend_from_slice(&chunk);
    }
    Ok(body)
}

async fn refuse<T>(ctx: &Ctx, found: &Asset, problem: &str) -> Result<T, ContentError> {
    tracing::warn!(
        repository = ctx.name(),
        path = found.path,
        problem,
        "the remote sent an answer the proxy cannot use; it is not kept"
    );
    if let Err(error) = store::delete_asset_if(&ctx.content, found).await {
        tracing::info!(
            repository = ctx.name(),
            path = found.path,
            %error,
            "the unusable answer of the remote was not removed"
        );
    }
    Err(bad_gateway(format!(
        "the remote answer for {} cannot be used: {problem}",
        found.path
    )))
}

fn key_of(package: &Package) -> Package {
    Package {
        scope: package.scope.to_ascii_lowercase(),
        name: package.name.to_ascii_lowercase(),
        version: package.version.clone(),
    }
}

fn listing_key(package: &Package) -> String {
    format!("{}.json", key_of(package).package_path())
}

fn release_key(package: &Package) -> String {
    format!("{}.json", key_of(package).release_path())
}

pub async fn recorded(ctx: &Ctx, package: &Package) -> Result<Option<Package>, ContentError> {
    let mut keys = vec![listing_key(package)];
    if package.version.is_some() {
        keys.push(release_key(package));
    }
    for key in keys {
        let Some(found) = store::find(ctx.db(), ctx.name(), &key).await? else {
            continue;
        };
        let swift = &found.attributes[ID];
        if let (Some(scope), Some(name)) = (swift["scope"].as_str(), swift["name"].as_str())
            && let Some(spelled) = Package::new(scope, name, package.version.as_deref())
            && key_of(&spelled) == key_of(package)
        {
            return Ok(Some(spelled));
        }
    }
    Ok(None)
}

struct Document<'a> {
    key: &'a str,
    remote: &'a str,
    query: Option<&'a str>,
    spelling: Option<&'a Package>,
    freshness: Freshness,
    kind: &'static str,
    limit: usize,
}

async fn document<T>(
    ctx: &Ctx,
    wanted: Document<'_>,
    parse: impl FnOnce(&[u8]) -> Result<T, String>,
) -> Result<Option<T>, ContentError> {
    let Document {
        key: path,
        remote: remote_path,
        query,
        spelling,
        freshness,
        kind,
        limit,
    } = wanted;
    let found = proxy::fetch_capped(
        ctx,
        path,
        freshness,
        Some(limit as u64),
        || async {
            proxy::remote_url(&ctx.repository, remote_path, query)
                .map(|url| Some(Origin::new(url).header(header::ACCEPT, JSON_ACCEPT)))
        },
        || {
            let put = PutAsset::cached(path).kind(kind).content_type(JSON_TYPE);
            match spelling {
                Some(spelled) => {
                    put.attributes(json!({ ID: {"scope": spelled.scope, "name": spelled.name} }))
                }
                None => put,
            }
        },
    )
    .await?;
    let Some(found) = found else {
        return Ok(None);
    };
    if found.size.max(0) as usize > limit {
        return refuse(ctx, &found, &format!("it is larger than {limit} bytes")).await;
    }
    let body = read(ctx, &found, limit).await?;
    match parse(&body) {
        Ok(parsed) => Ok(Some(parsed)),
        Err(problem) => refuse(ctx, &found, &problem).await,
    }
}

pub async fn versions(ctx: &Ctx, package: &Package) -> Result<Option<Vec<String>>, ContentError> {
    let wanted = Document {
        key: &listing_key(package),
        remote: &package.package_path(),
        query: None,
        spelling: Some(package),
        freshness: Freshness::Metadata,
        kind: LISTING_KIND,
        limit: MAX_LISTING,
    };
    document(ctx, wanted, parse_listing).await
}

pub async fn release(ctx: &Ctx, package: &Package) -> Result<Option<Value>, ContentError> {
    if package
        .version
        .as_ref()
        .is_none_or(|version| version.len() > MAX_VERSION)
    {
        return Ok(None);
    }
    let wanted = Document {
        key: &release_key(package),
        remote: &package.release_path(),
        query: None,
        spelling: Some(package),
        freshness: Freshness::Content,
        kind: RELEASE_KIND,
        limit: MAX_RELEASE,
    };
    document(ctx, wanted, |body| parse_release(package, body)).await
}

pub async fn identifiers(ctx: &Ctx, url: &str) -> Result<Option<BTreeSet<String>>, ContentError> {
    if url.len() > MAX_LOOKUP {
        tracing::info!(
            repository = ctx.name(),
            length = url.len(),
            "a URL longer than the proxy looks up is not asked of the remote"
        );
        return Ok(None);
    }
    let query = url::form_urlencoded::Serializer::new(String::new())
        .append_pair("url", url)
        .finish();
    let wanted = Document {
        key: &format!("{IDENTIFIERS_PREFIX}{}", URL_SAFE_NO_PAD.encode(url)),
        remote: "/identifiers",
        query: Some(&query),
        spelling: None,
        freshness: Freshness::Metadata,
        kind: IDENTIFIERS_KIND,
        limit: MAX_LOOKUP_ANSWER,
    };
    document(ctx, wanted, parse_identifiers)
        .await
        .map(|found| found.filter(|identifiers| !identifiers.is_empty()))
}

async fn immutable<F, Fut>(ctx: &Ctx, path: &str, fetch: F) -> Result<Option<Asset>, ContentError>
where
    F: FnOnce() -> Fut,
    Fut: Future<Output = Result<Option<Asset>, ContentError>>,
{
    if let Some(found) = store::find(ctx.db(), ctx.name(), path).await? {
        return Ok(Some(found));
    }
    let flight = flight(format!("{}|{path}", ctx.name()));
    let _held = flight.lock().await;
    if let Some(found) = store::find(ctx.db(), ctx.name(), path).await? {
        return Ok(Some(found));
    }
    fetch().await
}

async fn ask(
    ctx: &Ctx,
    url: url::Url,
    accept: &str,
) -> Result<Option<proxy::Remote>, ContentError> {
    let remote = proxy::request(ctx, url, &[(header::ACCEPT, accept.to_owned())]).await?;
    match remote.status {
        StatusCode::OK => Ok(Some(remote)),
        StatusCode::NOT_FOUND | StatusCode::GONE => Ok(None),
        StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => Err(bad_gateway(format!(
            "the remote refused the proxy's credentials ({})",
            remote.status
        ))),
        status => Err(bad_gateway(format!("the remote answered {status}"))),
    }
}

pub async fn manifest(
    ctx: &Ctx,
    package: &Package,
    swift: &Value,
    file: &str,
    advertised: &BTreeMap<String, String>,
) -> Result<Option<Asset>, ContentError> {
    let query = match file == archive::MANIFEST {
        true => None,
        false => match (
            advertised.contains_key(file),
            archive::variant_version(file),
        ) {
            (true, Some(version)) => Some(format!("swift-version={version}")),
            _ => return Ok(None),
        },
    };
    let path = package.manifest_path(file);
    immutable(ctx, &path, || async {
        let url = proxy::remote_url(
            &ctx.repository,
            &package.manifest_path(archive::MANIFEST),
            query.as_deref(),
        )?;
        let Some(remote) = ask(ctx, url, SWIFT_ACCEPT).await? else {
            return Ok(None);
        };
        check_disposition(&remote.headers, file)?;
        let alternates = match file == archive::MANIFEST {
            true => alternates_from(&remote.headers),
            false => BTreeMap::new(),
        };
        let body = remote.bytes(archive::MAX_MANIFEST).await?;
        let text = String::from_utf8(body)
            .map_err(|_| bad_gateway(format!("the remote sent a {file} that is not UTF-8")))?;
        let tools = archive::tools_version(&text).ok_or_else(|| {
            bad_gateway(format!(
                "the remote sent a {file} without a swift-tools-version"
            ))
        })?;
        let mut attributes = json!({ "toolsVersion": tools });
        if file == archive::MANIFEST {
            attributes["alternates"] = Value::Object(
                alternates
                    .into_iter()
                    .map(|(file, tools)| (file, Value::String(tools)))
                    .collect(),
            );
        }
        let put = PutAsset::cached(path.clone())
            .kind(MANIFEST_KIND)
            .content_type("text/x-swift")
            .attributes(json!({ ID: attributes }))
            .component(component_key(package, swift));
        store::put(ctx, put, astrum_blob::content_of(text.into_bytes()))
            .await
            .map(Some)
    })
    .await
}

pub async fn source_archive(
    ctx: &Ctx,
    package: &Package,
    swift: &Value,
) -> Result<Option<Asset>, ContentError> {
    let path = package.archive_path();
    immutable(ctx, &path, || async {
        let expected = swift["checksum"]
            .as_str()
            .ok_or_else(|| bad_gateway("the remote release names no checksum"))?
            .to_owned();
        let url = proxy::remote_url(&ctx.repository, &path, None)?;
        let Some(remote) = ask(ctx, url, ZIP_ACCEPT).await? else {
            return Ok(None);
        };
        let declared = declared_digest(&remote.headers)?;
        if let Some(length) = remote
            .header("content-length")
            .and_then(|value| value.parse::<u64>().ok())
            && length > MAX_ARCHIVE
        {
            return Err(bad_gateway(format!(
                "the source archive of {} is larger than {MAX_ARCHIVE} bytes",
                package.identifier()
            )));
        }
        let fault = Arc::new(Mutex::new(None));
        let written = match store::write_blob(ctx, bounded(remote.body, fault.clone())).await {
            Ok(written) => written,
            Err(error) => {
                let fault = fault.lock().expect("the fault lock is never poisoned").take();
                return Err(match fault {
                    Some(message) => bad_gateway(message),
                    None => error,
                });
            }
        };
        let actual = &written.digests.sha256;
        let matches = actual.eq_ignore_ascii_case(&expected)
            && declared
                .as_deref()
                .is_none_or(|declared| declared.eq_ignore_ascii_case(actual));
        if !matches {
            store::discard(ctx.content.clone(), &written.store, written.id.uuid());
            tracing::warn!(
                repository = ctx.name(),
                path,
                expected,
                declared,
                actual,
                "the remote sent a source archive that does not match its checksum; it is not kept"
            );
            return Err(bad_gateway(format!(
                "the source archive of {} {} from the remote does not match the checksum the remote declared",
                package.identifier(),
                package.version.clone().unwrap_or_default()
            )));
        }
        let put = PutAsset::cached(path.clone())
            .kind(ARCHIVE)
            .content_type("application/zip")
            .component(component_key(package, swift));
        store::adopt(ctx, put, &written).await.map(Some)
    })
    .await
}

fn bounded(body: ContentStream, fault: Arc<Mutex<Option<String>>>) -> ContentStream {
    let mut seen = 0u64;
    body.map(move |chunk| {
        let note = |message: String| {
            fault
                .lock()
                .expect("the fault lock is never poisoned")
                .get_or_insert(message)
                .clone()
        };
        let chunk = chunk.map_err(|error| {
            io::Error::other(note(format!(
                "the remote broke off the source archive: {error}"
            )))
        })?;
        seen = seen.saturating_add(chunk.len() as u64);
        match seen > MAX_ARCHIVE {
            true => Err(io::Error::other(note(format!(
                "the source archive from the remote is larger than {MAX_ARCHIVE} bytes"
            )))),
            false => Ok(chunk),
        }
    })
    .boxed()
}

fn parse_listing(body: &[u8]) -> Result<Vec<String>, String> {
    let value: Value = serde_json::from_slice(body).map_err(|_| "it is not JSON".to_owned())?;
    let releases = value["releases"]
        .as_object()
        .ok_or_else(|| "it has no releases object".to_owned())?;
    if releases.len() > MAX_VERSIONS {
        return Err(format!("it lists more than {MAX_VERSIONS} releases"));
    }
    if releases.keys().any(|version| version.len() > MAX_VERSION) {
        return Err(format!(
            "it lists a version longer than {MAX_VERSION} bytes"
        ));
    }
    let mut versions: Vec<String> = releases
        .iter()
        .filter(|(version, entry)| valid_version(version) && entry["problem"].is_null())
        .map(|(version, _)| version.clone())
        .collect();
    sort_descending(&mut versions);
    Ok(versions)
}

fn is_sha256(value: &str) -> bool {
    value.len() == 64 && value.bytes().all(|c| c.is_ascii_hexdigit())
}

fn signing_of(value: &Value) -> Result<Option<Value>, String> {
    if value.is_null() {
        return Ok(None);
    }
    let format = value["signatureFormat"].as_str().unwrap_or_default();
    let signature = value["signatureBase64Encoded"].as_str().unwrap_or_default();
    let format_fine = !format.is_empty()
        && format.len() <= MAX_SIGNATURE_FORMAT
        && format
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'.' | b'_'));
    let signature_fine = STANDARD
        .decode(signature)
        .is_ok_and(|bytes| !bytes.is_empty() && bytes.len() <= MAX_SIGNATURE);
    match format_fine && signature_fine {
        true => Ok(Some(json!({
            "signatureFormat": format,
            "signatureBase64Encoded": signature,
        }))),
        false => Err("the signature of its source archive cannot be read".to_owned()),
    }
}

fn parse_release(package: &Package, body: &[u8]) -> Result<Value, String> {
    let value: Value = serde_json::from_slice(body).map_err(|_| "it is not JSON".to_owned())?;
    if !value.is_object() {
        return Err("it is not an object".to_owned());
    }
    if !value["id"].is_null()
        && !value["id"]
            .as_str()
            .is_some_and(|id| id.eq_ignore_ascii_case(&package.identifier()))
    {
        return Err(format!("it is not the release of {}", package.identifier()));
    }
    if !value["version"].is_null() && value["version"].as_str() != package.version.as_deref() {
        return Err("it is the release of another version".to_owned());
    }
    let source = value["resources"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|resource| resource["name"] == "source-archive")
        .ok_or_else(|| "it names no source archive".to_owned())?;
    let checksum = source["checksum"]
        .as_str()
        .filter(|checksum| is_sha256(checksum))
        .ok_or_else(|| "the checksum of its source archive is not a SHA-256".to_owned())?;
    let metadata = match &value["metadata"] {
        Value::Null => json!({}),
        Value::Object(_) => value["metadata"].clone(),
        _ => return Err("its metadata is not an object".to_owned()),
    };
    if metadata.to_string().len() > MAX_PART {
        return Err(format!("its metadata is larger than {MAX_PART} bytes"));
    }
    let mut swift = Map::new();
    swift.insert(
        "checksum".to_owned(),
        Value::String(checksum.to_ascii_lowercase()),
    );
    if let Some(published) = value["publishedAt"]
        .as_str()
        .filter(|published| chrono::DateTime::parse_from_rfc3339(published).is_ok())
    {
        swift.insert(
            "publishedAt".to_owned(),
            Value::String(published.to_owned()),
        );
    }
    if let Some(description) = metadata["description"].as_str() {
        swift.insert(
            "description".to_owned(),
            Value::String(description.to_owned()),
        );
    }
    let listed = metadata["repositoryURLs"].as_array();
    if listed.is_some_and(|listed| {
        listed.len() > MAX_URLS
            || listed
                .iter()
                .filter_map(Value::as_str)
                .any(|url| url.len() > MAX_URL)
    }) {
        return Err(format!(
            "it lists more than {MAX_URLS} repository URLs or one longer than {MAX_URL} bytes"
        ));
    }
    let urls: Vec<String> = listed
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(|url| url.trim().to_owned())
        .filter(|url| !url.is_empty())
        .collect();
    if !urls.is_empty() {
        swift.insert("repositoryURLs".to_owned(), json!(urls));
    }
    if let Some(signing) = signing_of(&source["signing"])? {
        swift.insert("signing".to_owned(), signing);
    }
    swift.insert("metadata".to_owned(), metadata);
    let controlled = swift.iter().any(|(key, field)| {
        let free = matches!(key.as_str(), "description" | "metadata");
        controlled(key, false) || holds_control(field, free)
    }) || swift
        .get("metadata")
        .is_some_and(|metadata| holds_control(&metadata["repositoryURLs"], false));
    match controlled {
        true => Err("it holds a control character".to_owned()),
        false => Ok(Value::Object(swift)),
    }
}

fn controlled(text: &str, free: bool) -> bool {
    text.chars()
        .any(|c| c.is_control() && !(free && matches!(c, '\t' | '\n' | '\r')))
}

fn holds_control(value: &Value, free: bool) -> bool {
    match value {
        Value::String(text) => controlled(text, free),
        Value::Array(items) => items.iter().any(|item| holds_control(item, free)),
        Value::Object(fields) => fields
            .iter()
            .any(|(key, field)| controlled(key, false) || holds_control(field, free)),
        _ => false,
    }
}

fn valid_identifier(identifier: &str) -> bool {
    identifier
        .split_once('.')
        .is_some_and(|(scope, name)| valid_scope(scope) && valid_name(name))
}

fn parse_identifiers(body: &[u8]) -> Result<BTreeSet<String>, String> {
    let value: Value = serde_json::from_slice(body).map_err(|_| "it is not JSON".to_owned())?;
    let listed = value["identifiers"]
        .as_array()
        .ok_or_else(|| "it has no identifiers array".to_owned())?;
    if listed.len() > MAX_IDENTIFIERS {
        return Err(format!("it lists more than {MAX_IDENTIFIERS} identifiers"));
    }
    Ok(listed
        .iter()
        .filter_map(Value::as_str)
        .filter(|identifier| valid_identifier(identifier))
        .map(str::to_owned)
        .collect())
}

fn declared_digest(headers: &HeaderMap) -> Result<Option<String>, ContentError> {
    let mut found: Option<String> = None;
    for value in headers.get_all("digest") {
        let value = value
            .to_str()
            .map_err(|_| bad_gateway("the Digest header of the remote is not text"))?;
        for part in value.split(',') {
            let Some((algorithm, encoded)) = part.trim().split_once('=') else {
                continue;
            };
            if !algorithm.trim().eq_ignore_ascii_case("sha-256") {
                continue;
            }
            let hex = STANDARD
                .decode(encoded.trim())
                .ok()
                .filter(|bytes| bytes.len() == 32)
                .map(hex::encode)
                .ok_or_else(|| {
                    bad_gateway("the remote declared a SHA-256 digest that cannot be read")
                })?;
            if found.as_ref().is_some_and(|earlier| *earlier != hex) {
                return Err(bad_gateway(
                    "the remote declared two different SHA-256 digests",
                ));
            }
            found = Some(hex);
        }
    }
    Ok(found)
}

fn check_disposition(headers: &HeaderMap, file: &str) -> Result<(), ContentError> {
    let Some(value) = headers.get(header::CONTENT_DISPOSITION) else {
        return Ok(());
    };
    let other = || bad_gateway(format!("the remote answered another file than {file}"));
    let named = value
        .to_str()
        .map_err(|_| other())?
        .split(';')
        .filter_map(|part| part.trim().strip_prefix("filename="))
        .map(|name| name.trim().trim_matches('"'))
        .next();
    match named.is_some_and(|name| name != file) {
        true => Err(other()),
        false => Ok(()),
    }
}

fn alternates_from(headers: &HeaderMap) -> BTreeMap<String, String> {
    let mut found = BTreeMap::new();
    for value in headers.get_all(header::LINK) {
        let Ok(value) = value.to_str() else {
            tracing::info!("a Link header of the remote is not text; it names no manifests");
            continue;
        };
        for entry in value.split('<').skip(1) {
            let Some((_, params)) = entry.split_once('>') else {
                continue;
            };
            let mut alternate = false;
            let mut filename = None;
            let mut tools = None;
            for param in params.split(';') {
                let Some((key, raw)) = param.split_once('=') else {
                    continue;
                };
                let raw = raw.trim().trim_end_matches(',').trim().trim_matches('"');
                match key.trim().to_ascii_lowercase().as_str() {
                    "rel" => {
                        alternate = raw
                            .split_ascii_whitespace()
                            .any(|rel| rel.eq_ignore_ascii_case("alternate"))
                    }
                    "filename" => filename = Some(raw),
                    "swift-tools-version" => tools = Some(raw),
                    _ => {}
                }
            }
            if let (true, Some(file)) = (alternate, filename)
                && archive::variant_version(file).is_some()
                && found.len() < MAX_ALTERNATES
            {
                let tools = tools.filter(|tools| archive::swift_version(tools));
                found.insert(file.to_owned(), tools.unwrap_or_default().to_owned());
            }
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use axum::http::HeaderValue;

    use super::*;

    fn package() -> Package {
        Package::new("mona", "LinkedList", Some("1.1.1")).unwrap()
    }

    #[test]
    fn listings_keep_valid_versions_without_a_problem() {
        let body = json!({"releases": {
            "1.0.0": {"url": "https://remote.example/mona/LinkedList/1.0.0"},
            "1.1.1": {"url": "https://remote.example/mona/LinkedList/1.1.1"},
            "1.2.0": {"problem": {"status": 410, "title": "Gone"}},
            "../x": {},
        }});
        assert_eq!(
            parse_listing(body.to_string().as_bytes()).unwrap(),
            ["1.1.1", "1.0.0"]
        );
        assert!(parse_listing(b"<html></html>").is_err());
        assert!(parse_listing(b"{\"releases\": []}").is_err());
        let many: Map<String, Value> = (0..=MAX_VERSIONS)
            .map(|minor| (format!("1.{minor}.0"), json!({})))
            .collect();
        assert!(parse_listing(json!({"releases": many}).to_string().as_bytes()).is_err());
        let long = format!("1.0.0-{}", "a".repeat(MAX_VERSION));
        assert!(parse_listing(json!({"releases": {long: {}}}).to_string().as_bytes()).is_err());
        let identifiers: Vec<String> = (0..=MAX_IDENTIFIERS).map(|n| format!("a.b{n}")).collect();
        assert!(
            parse_identifiers(json!({ "identifiers": identifiers }).to_string().as_bytes())
                .is_err()
        );
    }

    #[test]
    fn release_metadata_with_too_much_or_control_characters_is_refused() {
        let release = |metadata: Value, signature: String| {
            json!({"resources": [{"name": "source-archive", "checksum": "ab".repeat(32),
                "signing": {"signatureFormat": "cms-1.0.0", "signatureBase64Encoded": signature}}],
                "metadata": metadata})
            .to_string()
        };
        let small = STANDARD.encode([1u8; 16]);
        for accepted in [
            json!({"description": "d"}),
            json!({"description": "one\r\ntwo\tthree"}),
        ] {
            assert!(parse_release(&package(), release(accepted, small.clone()).as_bytes()).is_ok());
        }
        for refused in [
            release(json!({"description": "a\u{0}b"}), small.clone()),
            release(
                json!({"repositoryURLs": ["https://x.example/a\nb"]}),
                small.clone(),
            ),
            release(json!({"author": {"na\u{1b}me": "x"}}), small.clone()),
            release(json!({"description": "x".repeat(MAX_PART)}), small.clone()),
            release(
                json!({"repositoryURLs": vec!["https://x.example/a"; MAX_URLS + 1]}),
                small.clone(),
            ),
            release(
                json!({"repositoryURLs": [format!("https://x.example/{}", "a".repeat(MAX_URL))]}),
                small.clone(),
            ),
            release(json!({}), STANDARD.encode(vec![1u8; MAX_SIGNATURE + 1])),
        ] {
            assert!(parse_release(&package(), refused.as_bytes()).is_err());
        }
    }

    #[test]
    fn a_release_must_be_the_one_asked_for_and_name_a_checksum() {
        let checksum = "ab".repeat(32);
        let release = |id: &str, version: &str, checksum: &str, signing: Value| {
            json!({"id": id, "version": version, "resources": [
                {"name": "source-archive", "type": "application/zip", "checksum": checksum, "signing": signing}
            ], "metadata": {"description": "d", "repositoryURLs": [" https://github.com/mona/LinkedList.git", ""]}})
            .to_string()
        };
        let swift = parse_release(
            &package(),
            release("Mona.linkedlist", "1.1.1", &checksum, Value::Null).as_bytes(),
        )
        .unwrap();
        assert_eq!(swift["checksum"], checksum);
        assert_eq!(
            swift["repositoryURLs"],
            json!(["https://github.com/mona/LinkedList.git"])
        );
        assert_eq!(swift["description"], "d");
        for refused in [
            release("other.Package", "1.1.1", &checksum, Value::Null),
            release("mona.LinkedList", "1.0.0", &checksum, Value::Null),
            release("mona.LinkedList", "1.1.1", "abc", Value::Null),
            release(
                "mona.LinkedList",
                "1.1.1",
                &checksum,
                json!({"signatureFormat": "cms 1\r\n", "signatureBase64Encoded": "AAAA"}),
            ),
        ] {
            assert!(
                parse_release(&package(), refused.as_bytes()).is_err(),
                "{refused}"
            );
        }
        let signed = parse_release(
            &package(),
            release(
                "mona.LinkedList",
                "1.1.1",
                &checksum,
                json!({"signatureFormat": "cms-1.0.0", "signatureBase64Encoded": "AAAA"}),
            )
            .as_bytes(),
        )
        .unwrap();
        assert_eq!(signed["signing"]["signatureFormat"], "cms-1.0.0");
    }

    #[test]
    fn headers_of_the_remote_are_read_strictly() {
        let mut headers = HeaderMap::new();
        headers.insert(
            header::LINK,
            HeaderValue::from_static(
                "<https://remote.example/a/b/1.0.0/Package.swift?swift-version=4.2>; rel=\"alternate\"; filename=\"Package@swift-4.2.swift\"; swift-tools-version=\"4.2\", \
                 <https://other.example/x>; rel=\"alternate\"; filename=\"../../etc/passwd\", \
                 <https://remote.example/a/b/1.0.0/Package.swift?swift-version=6>; rel=alternate; filename=Package@swift-6.swift; swift-tools-version=\"six\"",
            ),
        );
        let alternates = alternates_from(&headers);
        assert_eq!(
            alternates.into_iter().collect::<Vec<_>>(),
            [
                ("Package@swift-4.2.swift".to_owned(), "4.2".to_owned()),
                ("Package@swift-6.swift".to_owned(), String::new()),
            ]
        );
        headers.insert(
            "digest",
            HeaderValue::from_static(
                "sha-512=xyz, sha-256=AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=",
            ),
        );
        assert_eq!(declared_digest(&headers).unwrap(), Some("00".repeat(32)));
        headers.insert("digest", HeaderValue::from_static("sha-256=AAAA"));
        assert!(declared_digest(&headers).is_err());
        headers.insert(
            header::CONTENT_DISPOSITION,
            HeaderValue::from_static("attachment; filename=\"Package.swift\""),
        );
        assert!(check_disposition(&headers, "Package.swift").is_ok());
        assert!(check_disposition(&headers, "Package@swift-4.2.swift").is_err());
        assert!(valid_identifier("mona.LinkedList") && !valid_identifier("mona.Linked.List"));
    }
}

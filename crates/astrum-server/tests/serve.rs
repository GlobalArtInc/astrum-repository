use std::path::PathBuf;

use astrum_server::Server;
use astrum_server::check::{check, status};
use astrum_server::config::{Config, LogConfig};
use astrum_testkit::TestDatabase;

fn plain_client() -> reqwest::Client {
    reqwest::Client::builder()
        .tls_backend_preconfigured(astrum_testkit::tls::client_config(&[]))
        .build()
        .unwrap()
}

fn config(test: &TestDatabase, data_dir: PathBuf) -> Config {
    Config {
        listen: "127.0.0.1:0".parse().unwrap(),
        data_dir: data_dir.clone(),
        database: Some(test.config()),
        log: LogConfig::default(),
        secrets_key: data_dir.join("etc/secrets.key"),
        web_dir: data_dir.join("web"),
        ldap_cache_ttl: std::time::Duration::from_secs(300),
        connectors: Default::default(),
        trusted_proxies: Default::default(),
        external_tokens: false,
        demo: false,
        file: data_dir.join("etc/astrum.toml"),
        file_found: false,
    }
}

#[tokio::test]
async fn the_server_starts_answers_and_stops() {
    let test = TestDatabase::create().await;
    let data = tempfile::tempdir().unwrap();
    let config = config(&test, data.path().join("data"));

    let server = Server::start(&config).await.unwrap();
    let address = server.local_addr();
    assert!(config.data_dir.join("tmp").is_dir());
    assert!(config.data_dir.join("blobs/default/content").is_dir());

    let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
    let running = tokio::spawn(server.run(async {
        let _ = stopped.await;
    }));

    check(address).await.unwrap();
    assert_eq!(
        status(address, astrum_api::STATUS_WRITABLE).await.unwrap(),
        200
    );
    assert_eq!(status(address, "/nothing-here").await.unwrap(), 404);

    stop.send(()).unwrap();
    running.await.unwrap().unwrap();
    assert!(check(address).await.is_err());
}

#[tokio::test]
async fn a_second_start_finds_the_schema_ready() {
    let test = TestDatabase::create().await;
    let data = tempfile::tempdir().unwrap();
    let config = config(&test, data.path().to_owned());

    let applied = astrum_server::migrate(&config).await.unwrap();
    assert!(!applied.is_empty());
    assert!(astrum_server::migrate(&config).await.unwrap().is_empty());
    let server = Server::start(&config).await.unwrap();
    drop(server);
}

#[tokio::test]
async fn without_a_database_the_server_does_not_start() {
    let data = tempfile::tempdir().unwrap();
    let config = Config {
        database: None,
        ..config(&TestDatabase::create().await, data.path().to_owned())
    };
    let error = Server::start(&config).await.err().unwrap().to_string();
    assert!(error.contains("ASTRUM_DATABASE_URL"), "{error}");
}

#[test]
fn an_invalid_trusted_proxy_stops_the_start_before_anything_is_opened() {
    for (value, shown) in [
        ("10.0.0.0/8,gateway", "\"gateway\""),
        ("10.0.0.0/8,::/0", "list the proxies"),
    ] {
        let data = tempfile::tempdir().unwrap();
        let output = std::process::Command::new(env!("CARGO_BIN_EXE_astrum"))
            .env("ASTRUM_DATA_DIR", data.path())
            .env("ASTRUM_TRUSTED_PROXIES", value)
            .env_remove("ASTRUM_CONFIG")
            .env_remove("ASTRUM_DATABASE_URL")
            .output()
            .unwrap();
        assert!(!output.status.success(), "{value}");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(stderr.contains("ASTRUM_TRUSTED_PROXIES"), "{stderr}");
        assert!(stderr.contains(shown), "{stderr}");
    }
}

#[tokio::test]
async fn trusted_proxies_reach_the_running_state() {
    let test = TestDatabase::create().await;
    let data = tempfile::tempdir().unwrap();
    let config = Config {
        trusted_proxies: astrum_api::client::TrustedProxies::parse(["10.0.0.0/8"]).unwrap(),
        ..config(&test, data.path().to_owned())
    };
    let server = Server::start(&config).await.unwrap();
    assert!(
        server
            .state()
            .trusted_proxies()
            .contains("10.1.2.3".parse().unwrap())
    );
    assert!(
        !server
            .state()
            .trusted_proxies()
            .contains("192.0.2.1".parse().unwrap())
    );
}

#[tokio::test]
async fn a_demo_server_refuses_changes_and_stops_cleanly() {
    let test = TestDatabase::create().await;
    let data = tempfile::tempdir().unwrap();
    let config = Config {
        demo: true,
        ..config(&test, data.path().join("data"))
    };
    let server = Server::start(&config).await.unwrap();
    assert!(server.state().demo());
    assert!(server.state().content().upstream_blocked());
    let address = server.local_addr();
    let password = std::fs::read_to_string(config.data_dir.join("admin.password"))
        .unwrap()
        .trim()
        .to_owned();
    let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
    let running = tokio::spawn(server.run(async {
        let _ = stopped.await;
    }));
    check(address).await.unwrap();

    let refused = plain_client()
        .post(format!(
            "http://{address}/service/rest/v1/repositories/raw/hosted"
        ))
        .basic_auth("admin", Some(&password))
        .header("content-type", "application/json")
        .body(r#"{"name": "files"}"#)
        .send()
        .await
        .unwrap();
    assert_eq!(refused.status(), 403);
    let body: serde_json::Value = serde_json::from_str(&refused.text().await.unwrap()).unwrap();
    assert_eq!(body["message"], astrum_api::demo::REFUSED_MESSAGE);

    stop.send(()).unwrap();
    running.await.unwrap().unwrap();
}

fn ip_allow_reset(data: &std::path::Path, url: Option<&str>) -> std::process::Output {
    let mut command = std::process::Command::new(env!("CARGO_BIN_EXE_astrum"));
    command
        .env("ASTRUM_DATA_DIR", data)
        .env_remove("ASTRUM_CONFIG")
        .env_remove("ASTRUM_DATABASE_URL")
        .args(["ip-allow", "reset"]);
    if let Some(url) = url {
        command.env("ASTRUM_DATABASE_URL", url);
    }
    command.output().unwrap()
}

#[tokio::test]
async fn the_ip_allow_reset_command_reopens_a_stopped_server() {
    use astrum_security::ip_allow::{IP_ALLOW_KEY, IpAllowSettings, Surface};
    let test = TestDatabase::create().await;
    let data = tempfile::tempdir().unwrap();
    let config = config(&test, data.path().to_owned());
    let server = Server::start(&config).await.unwrap();
    let locked = IpAllowSettings {
        management: vec!["192.0.2.1".to_owned()],
        ..Default::default()
    };
    astrum_db::setting::put(server.state().db().conn(), IP_ALLOW_KEY, &locked)
        .await
        .unwrap();
    server.state().security().changed().await.unwrap();
    assert!(
        server
            .state()
            .security()
            .model()
            .ip_allow
            .restricts(Surface::Management)
    );
    let before =
        astrum_db::revision::current(server.state().db().conn(), astrum_db::revision::SECURITY)
            .await
            .unwrap();
    drop(server);

    let url = test.url().expose().to_owned();
    let output = ip_allow_reset(data.path(), Some(&url));
    assert!(output.status.success(), "{output:?}");
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("every address is allowed"), "{stdout}");

    let server = Server::start(&config).await.unwrap();
    let state = server.state();
    assert!(
        !state
            .security()
            .model()
            .ip_allow
            .restricts(Surface::Management)
    );
    let after = astrum_db::revision::current(state.db().conn(), astrum_db::revision::SECURITY)
        .await
        .unwrap();
    assert!(after > before, "{after} {before}");
    let stored: IpAllowSettings = astrum_db::setting::get(state.db().conn(), IP_ALLOW_KEY)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(stored, IpAllowSettings::default());
}

#[test]
fn the_ip_allow_reset_command_fails_with_the_reason() {
    let data = tempfile::tempdir().unwrap();
    let output = ip_allow_reset(data.path(), None);
    assert_eq!(output.status.code(), Some(1), "{output:?}");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("astrum ip-allow reset:"), "{stderr}");
    assert!(stderr.contains("ASTRUM_DATABASE_URL"), "{stderr}");
    let output = ip_allow_reset(data.path(), Some("postgres://nobody@127.0.0.1:1/none"));
    assert_eq!(output.status.code(), Some(1), "{output:?}");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("astrum ip-allow reset:"), "{stderr}");
    assert!(!String::from_utf8_lossy(&output.stdout).contains("cleared"));
}

#[test]
fn the_version_line_names_the_product() {
    assert!(astrum_server::version_line().starts_with("Astrum Repository 3."));
}

async fn fetch(address: std::net::SocketAddr, path: &str) -> (u16, String) {
    fetch_on(address, &address.to_string(), path).await
}

async fn fetch_on(address: std::net::SocketAddr, host: &str, path: &str) -> (u16, String) {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let mut stream = tokio::net::TcpStream::connect(address).await.unwrap();
    let request = format!("GET {path} HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\n\r\n");
    stream.write_all(request.as_bytes()).await.unwrap();
    let mut reply = String::new();
    stream.read_to_string(&mut reply).await.unwrap();
    let status = reply
        .split_ascii_whitespace()
        .nth(1)
        .and_then(|code| code.parse().ok())
        .unwrap();
    (status, reply)
}

#[tokio::test]
async fn the_server_serves_the_ui_next_to_the_api() {
    let test = TestDatabase::create().await;
    let data = tempfile::tempdir().unwrap();
    let config = config(&test, data.path().join("data"));
    std::fs::create_dir_all(config.web_dir.join("assets")).unwrap();
    std::fs::write(
        config.web_dir.join("index.html"),
        "<!doctype html><title>astrum-ui-marker</title>",
    )
    .unwrap();
    std::fs::write(config.web_dir.join("assets/app-1.js"), "1").unwrap();

    let server = Server::start(&config).await.unwrap();
    let address = server.local_addr();
    let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
    let running = tokio::spawn(server.run(async {
        let _ = stopped.await;
    }));
    check(address).await.unwrap();

    for path in ["/", "/browse/maven-releases/org", "/login?returnTo=%2F"] {
        let (status, reply) = fetch(address, path).await;
        assert_eq!(status, 200, "{path}");
        assert!(reply.contains("astrum-ui-marker"), "{path}");
        assert!(
            reply
                .to_ascii_lowercase()
                .contains("content-security-policy: default-src 'self'"),
            "{path}"
        );
    }
    let (status, reply) = fetch(address, "/assets/app-1.js").await;
    assert_eq!(status, 200);
    assert!(reply.to_ascii_lowercase().contains("immutable"));
    let (status, reply) = fetch(address, astrum_api::STATUS).await;
    assert_eq!(status, 200);
    assert!(!reply.contains("astrum-ui-marker"));
    for path in [
        "/service/rest/v1/nothing",
        "/repository/missing/a.txt",
        "/v2/missing/manifests/latest",
    ] {
        let (status, reply) = fetch(address, path).await;
        assert!(status >= 400, "{path}: {status}");
        assert!(!reply.contains("astrum-ui-marker"), "{path}");
    }

    let password = std::fs::read_to_string(config.data_dir.join("admin.password")).unwrap();
    let client = plain_client();
    let created = client
        .post(format!("http://{address}/service/rest/v1/repositories/raw/hosted"))
        .basic_auth("admin", Some(&password))
        .header("content-type", "application/json")
        .body(serde_json::json!({
            "name": "files",
            "online": true,
            "storage": {"blobStoreName": "default", "strictContentTypeValidation": true, "writePolicy": "ALLOW"},
            "raw": {"contentDisposition": "INLINE"},
            "domain": {"host": "files.example.org"},
        }).to_string())
        .send()
        .await
        .unwrap();
    assert_eq!(created.status(), 201);
    let uploaded = client
        .put(format!("http://{address}/repository/files/tool/install.sh"))
        .basic_auth("admin", Some(&password))
        .body("echo domain-marker")
        .send()
        .await
        .unwrap();
    assert_eq!(uploaded.status(), 201);
    let on_domain = |path: &'static str| {
        client
            .get(format!("http://{address}{path}"))
            .header("host", "files.example.org")
            .basic_auth("admin", Some(&password))
            .send()
    };
    eventually("the domain is served", async || {
        match on_domain("/tool/install.sh").await {
            Ok(reply) => reply.text().await.unwrap_or_default() == "echo domain-marker",
            Err(_) => false,
        }
    })
    .await;
    let (status, reply) = fetch_on(address, "files.example.org", "/browse/files").await;
    assert!(status >= 400, "{status}");
    assert!(!reply.contains("astrum-ui-marker"));
    let (status, reply) = fetch(address, "/browse/files").await;
    assert_eq!(status, 200);
    assert!(reply.contains("astrum-ui-marker"));

    stop.send(()).unwrap();
    running.await.unwrap().unwrap();
}

fn free_port() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

async fn eventually(what: &str, mut condition: impl AsyncFnMut() -> bool) {
    for _ in 0..100 {
        if condition().await {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    panic!("{what} did not happen in time");
}

#[tokio::test]
async fn docker_connectors_follow_the_repository_configuration() {
    let test = TestDatabase::create().await;
    let data = tempfile::tempdir().unwrap();
    let key = rcgen::KeyPair::generate().unwrap();
    let certificate = rcgen::CertificateParams::new(vec!["127.0.0.1".to_owned()])
        .unwrap()
        .self_signed(&key)
        .unwrap();
    std::fs::write(data.path().join("connector.crt"), certificate.pem()).unwrap();
    std::fs::write(data.path().join("connector.key"), key.serialize_pem()).unwrap();
    let mut config = config(&test, data.path().join("data"));
    config.connectors.tls_certificate = Some(data.path().join("connector.crt"));
    config.connectors.tls_key = Some(data.path().join("connector.key"));

    let server = Server::start(&config).await.unwrap();
    let address = server.local_addr();
    let password = std::fs::read_to_string(config.data_dir.join("admin.password")).unwrap();
    let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
    let running = tokio::spawn(server.run(async {
        let _ = stopped.await;
    }));
    check(address).await.unwrap();

    let client = reqwest::Client::builder()
        .tls_backend_preconfigured(astrum_testkit::tls::client_config(std::slice::from_ref(
            certificate.der(),
        )))
        .build()
        .unwrap();
    let (http, https) = (free_port(), free_port());
    let document = |http: Option<u16>, https: Option<u16>| {
        serde_json::json!({
            "name": "ported",
            "online": true,
            "storage": {"blobStoreName": "default", "strictContentTypeValidation": true, "writePolicy": "ALLOW"},
            "docker": {"v1Enabled": false, "forceBasicAuth": true, "httpPort": http, "httpsPort": https},
        })
    };
    let created = client
        .post(format!(
            "http://{address}/service/rest/v1/repositories/docker/hosted"
        ))
        .basic_auth("admin", Some(&password))
        .header("content-type", "application/json")
        .body(document(Some(http), Some(https)).to_string())
        .send()
        .await
        .unwrap();
    assert_eq!(created.status(), 201);

    for url in [
        format!("http://127.0.0.1:{http}/v2/"),
        format!("https://127.0.0.1:{https}/v2/"),
    ] {
        eventually(&format!("{url} answering"), async || {
            client
                .get(&url)
                .send()
                .await
                .is_ok_and(|reply| reply.status() == 401)
        })
        .await;
        let signed = client
            .get(format!("{url}_catalog"))
            .basic_auth("admin", Some(&password))
            .send()
            .await
            .unwrap();
        assert_eq!(signed.status(), 200, "{url}");
        assert_eq!(
            signed.text().await.unwrap(),
            r#"{"repositories":[]}"#,
            "{url}"
        );
    }
    let status = client
        .get(format!("https://127.0.0.1:{https}{}", astrum_api::STATUS))
        .send()
        .await
        .unwrap();
    assert_eq!(status.status(), 200);

    let refused = client
        .put(format!(
            "http://{address}/service/rest/v1/repositories/docker/hosted/ported"
        ))
        .basic_auth("admin", Some(&password))
        .header("content-type", "application/json")
        .body(document(Some(address.port()), None).to_string())
        .send()
        .await
        .unwrap();
    assert_eq!(refused.status(), 400);
    let updated = client
        .put(format!(
            "http://{address}/service/rest/v1/repositories/docker/hosted/ported"
        ))
        .basic_auth("admin", Some(&password))
        .header("content-type", "application/json")
        .body(document(None, None).to_string())
        .send()
        .await
        .unwrap();
    assert_eq!(updated.status(), 204);
    for port in [http, https] {
        eventually(&format!("port {port} closing"), async || {
            tokio::net::TcpStream::connect(("127.0.0.1", port))
                .await
                .is_err()
        })
        .await;
    }

    stop.send(()).unwrap();
    running.await.unwrap().unwrap();
}

fn reset_command(test: &TestDatabase, data: &std::path::Path, user: &str) -> std::process::Output {
    std::process::Command::new(env!("CARGO_BIN_EXE_astrum"))
        .env("ASTRUM_DATA_DIR", data)
        .env("ASTRUM_DATABASE_URL", test.url().expose())
        .env_remove("ASTRUM_CONFIG")
        .args(["two-factor", "reset", user])
        .output()
        .unwrap()
}

#[tokio::test]
async fn the_command_line_resets_the_second_factor_of_a_user() {
    use astrum_security::totp::{self, TotpSecret};
    use astrum_security::two_factor::store::Confirmation;

    let test = TestDatabase::create().await;
    let data = tempfile::tempdir().unwrap();
    let db = test.migrated().await;
    astrum_security::bootstrap(db.conn(), data.path())
        .await
        .unwrap();
    let security = astrum_security::Security::load(db.conn().clone())
        .await
        .unwrap()
        .with_secrets(astrum_security::SecretBox::from_key([7; 32]));
    let pending = security
        .begin_totp(
            "admin",
            "AstrumAuthenticatingRealm",
            "Astrum",
            "admin",
            "127.0.0.1",
        )
        .await
        .unwrap();
    let secret = TotpSecret::from_base32(&pending.secret).unwrap();
    let now = std::time::SystemTime::now();
    let seconds = now.duration_since(std::time::UNIX_EPOCH).unwrap().as_secs();
    let code = totp::code_at(&secret, totp::step_at(seconds));
    let outcome = security
        .confirm_totp("admin", &pending.ceremony, &code, now.into())
        .await
        .unwrap();
    assert!(matches!(outcome, Confirmation::Enrolled { .. }));
    assert!(security.summary("admin").await.unwrap().enrolled());

    let unknown = reset_command(&test, data.path(), "nobody");
    assert_eq!(unknown.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&unknown.stderr).contains("nobody"));
    assert!(security.summary("admin").await.unwrap().enrolled());

    let output = reset_command(&test, data.path(), "admin");
    assert_eq!(
        output.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&output.stdout).trim(),
        "second factor of admin was reset"
    );
    assert!(!security.summary("admin").await.unwrap().enrolled());
}

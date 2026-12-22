use std::str::FromStr;
use std::sync::LazyLock;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use astrum_db::{DEFAULT_SCHEMA, DatabaseConfig, DatabaseUrl, MIGRATIONS};
use sea_orm::sqlx::postgres::{PgConnectOptions, PgConnection};
use sea_orm::sqlx::{self, AssertSqlSafe, ConnectOptions, Connection, Executor, Row};
use sha2::{Digest, Sha256};

const PREFIX: &str = "astrum_test_template_";
const BUILD_LOCK: i64 = i64::from_be_bytes(*b"astrtmpl");
const LOCK_WAIT: &str = "120s";
const RETRY_PAUSE: Duration = Duration::from_millis(25);
const RETRY_ATTEMPTS: u32 = 100;
const RETRY_WINDOW: Duration = Duration::from_secs(5);
const RETRYABLE: [&str; 3] = ["55006", "40P01", "55P03"];

static NAME: LazyLock<String> = LazyLock::new(|| format!("{PREFIX}{}", fingerprint()));
static NEXT: AtomicU32 = AtomicU32::new(0);

pub(crate) fn name() -> &'static str {
    &NAME
}

pub(crate) async fn clone_into(admin: &DatabaseUrl, database: &str) {
    let template = name();
    let mut conn = connect(admin).await;
    if !exists(&mut conn, template).await {
        build(&mut conn, admin, template).await;
    }
    run(
        &mut conn,
        format!("DROP DATABASE IF EXISTS \"{database}\" WITH (FORCE)"),
    )
    .await;
    retrying(
        &mut conn,
        format!("CREATE DATABASE \"{database}\" TEMPLATE \"{template}\""),
    )
    .await;
    conn.close()
        .await
        .unwrap_or_else(|error| panic!("cannot close the connection to {admin}: {error}"));
}

async fn build(conn: &mut PgConnection, admin: &DatabaseUrl, template: &str) {
    lock(conn, template).await;
    if !exists(conn, template).await {
        let staging = staging_name();
        run(conn, format!("CREATE DATABASE \"{staging}\"")).await;
        if let Err(error) = migrate(admin.with_database(&staging)).await {
            let drop = format!("DROP DATABASE IF EXISTS \"{staging}\" WITH (FORCE)");
            if let Err(drop_error) = conn.execute(AssertSqlSafe(drop)).await {
                eprintln!("the database {staging} was left behind: {drop_error}");
            }
            panic!("cannot migrate the template database {staging}: {error}");
        }
        retrying(
            conn,
            format!("ALTER DATABASE \"{staging}\" RENAME TO \"{template}\""),
        )
        .await;
    }
    unlock(conn, template).await;
}

async fn lock(conn: &mut PgConnection, template: &str) {
    conn.execute(sqlx::query("SELECT pg_advisory_lock($1)").bind(BUILD_LOCK))
        .await
        .unwrap_or_else(|error| {
            panic!("cannot take the lock that guards the build of {template} within {LOCK_WAIT}: {error}")
        });
}

async fn unlock(conn: &mut PgConnection, template: &str) {
    let released: bool = conn
        .fetch_one(sqlx::query("SELECT pg_advisory_unlock($1)").bind(BUILD_LOCK))
        .await
        .and_then(|row| row.try_get(0))
        .unwrap_or_else(|error| panic!("cannot release the lock of {template}: {error}"));
    assert!(
        released,
        "the lock of {template} was not held by this session"
    );
}

async fn migrate(url: DatabaseUrl) -> Result<(), astrum_db::Error> {
    let db = astrum_db::Database::connect(&DatabaseConfig::new(url)).await?;
    let migrated = db.migrate().await;
    let closed = db.close().await;
    migrated?;
    closed
}

async fn connect(admin: &DatabaseUrl) -> PgConnection {
    let options = PgConnectOptions::from_str(admin.expose())
        .unwrap_or_else(|error| panic!("{admin} is not a PostgreSQL address: {error}"))
        .disable_statement_logging();
    let mut conn = PgConnection::connect_with(&options)
        .await
        .unwrap_or_else(|error| panic!("cannot reach the test server {admin}: {error}"));
    run(&mut conn, format!("SET lock_timeout = '{LOCK_WAIT}'")).await;
    conn
}

async fn exists(conn: &mut PgConnection, database: &str) -> bool {
    conn.fetch_optional(
        sqlx::query("SELECT 1 FROM pg_database WHERE datname = $1").bind(database.to_owned()),
    )
    .await
    .unwrap_or_else(|error| panic!("cannot look up the database {database}: {error}"))
    .is_some()
}

async fn run(conn: &mut PgConnection, statement: String) {
    conn.execute(AssertSqlSafe(statement.as_str()))
        .await
        .unwrap_or_else(|error| panic!("`{statement}` failed: {error}"));
}

async fn retrying(conn: &mut PgConnection, statement: String) {
    let started = Instant::now();
    let mut attempt = 1;
    loop {
        match conn.execute(AssertSqlSafe(statement.as_str())).await {
            Ok(_) => return,
            Err(error)
                if retryable(&error)
                    && attempt < RETRY_ATTEMPTS
                    && started.elapsed() < RETRY_WINDOW =>
            {
                attempt += 1;
                tokio::time::sleep(RETRY_PAUSE).await;
            }
            Err(error) => panic!("`{statement}` failed after {attempt} attempts: {error}"),
        }
    }
}

fn retryable(error: &sqlx::Error) -> bool {
    error
        .as_database_error()
        .and_then(|error| error.code())
        .is_some_and(|code| RETRYABLE.contains(&code.as_ref()))
}

fn fingerprint() -> String {
    let migrations = MIGRATIONS
        .all()
        .unwrap_or_else(|error| panic!("cannot read the embedded migrations: {error}"));
    let mut hasher = Sha256::new();
    feed(&mut hasher, MIGRATIONS.ledger().as_bytes());
    feed(&mut hasher, DEFAULT_SCHEMA.as_bytes());
    for migration in &migrations {
        feed(&mut hasher, &migration.stamp.to_be_bytes());
        feed(&mut hasher, migration.name.as_bytes());
        feed(&mut hasher, migration.up.as_bytes());
        feed(&mut hasher, migration.checksum().as_bytes());
        feed(&mut hasher, &[u8::from(migration.down.is_some())]);
        feed(
            &mut hasher,
            migration.down.as_deref().unwrap_or_default().as_bytes(),
        );
    }
    hasher.finalize()[..8]
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn feed(hasher: &mut Sha256, part: &[u8]) {
    hasher.update((part.len() as u64).to_be_bytes());
    hasher.update(part);
}

fn staging_name() -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.subsec_nanos())
        .unwrap_or_default();
    format!(
        "{PREFIX}tmp_{}_{}_{nanos}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    )
}

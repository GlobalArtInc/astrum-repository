pub mod ldap;
pub mod oidc;
pub mod openpgp;
pub mod s3;
mod template;
pub mod tls;

#[cfg(test)]
mod tests;

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use astrum_db::{DatabaseConfig, DatabaseUrl};
use sea_orm::{ConnectionTrait, Database};

pub const ADMIN_URL: &str = "ASTRUM_TEST_DATABASE_URL";

static NEXT: AtomicU32 = AtomicU32::new(0);

pub struct TestDatabase {
    admin: DatabaseUrl,
    url: DatabaseUrl,
    touched: AtomicBool,
}

impl TestDatabase {
    pub async fn create() -> Self {
        let admin = admin_url();
        let name = unique_name();
        let conn = Database::connect(admin.expose())
            .await
            .unwrap_or_else(|error| panic!("cannot reach the test server {admin}: {error}"));
        conn.execute_unprepared(&format!("CREATE DATABASE \"{name}\""))
            .await
            .unwrap_or_else(|error| panic!("cannot create the test database {name}: {error}"));
        let _ = conn.close().await;
        Self {
            url: admin.with_database(&name),
            admin,
            touched: AtomicBool::new(false),
        }
    }

    pub fn name(&self) -> &str {
        self.touch();
        self.url.database()
    }

    pub fn url(&self) -> &DatabaseUrl {
        self.touch();
        &self.url
    }

    pub fn admin_url(&self) -> &DatabaseUrl {
        self.touch();
        &self.admin
    }

    pub fn config(&self) -> DatabaseConfig {
        self.touch();
        DatabaseConfig::new(self.url.clone())
    }

    pub async fn connect(&self) -> astrum_db::Database {
        self.touch();
        self.open().await
    }

    pub async fn migrated(&self) -> astrum_db::Database {
        if !self.touched.swap(true, Ordering::SeqCst) {
            template::clone_into(&self.admin, self.url.database()).await;
        }
        let db = self.open().await;
        db.migrate()
            .await
            .expect("migrations apply to an empty database");
        db
    }

    fn touch(&self) {
        self.touched.store(true, Ordering::SeqCst);
    }

    async fn open(&self) -> astrum_db::Database {
        astrum_db::Database::connect(&DatabaseConfig::new(self.url.clone()))
            .await
            .expect("the test database accepts connections")
    }
}

impl Drop for TestDatabase {
    fn drop(&mut self) {
        let admin = self.admin.clone();
        let name = self.url.database().to_owned();
        let dropped = std::thread::spawn(move || {
            let runtime = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .ok()?;
            runtime.block_on(async {
                let conn = Database::connect(admin.expose()).await.ok()?;
                let result = conn
                    .execute_unprepared(&format!("DROP DATABASE IF EXISTS \"{name}\" WITH (FORCE)"))
                    .await;
                let _ = conn.close().await;
                result.ok()
            })
        })
        .join();
        if !matches!(dropped, Ok(Some(_))) {
            eprintln!("the test database {} was left behind", self.url.database());
        }
    }
}

fn admin_url() -> DatabaseUrl {
    let value = std::env::var(ADMIN_URL).unwrap_or_else(|_| {
        panic!(
            "set {ADMIN_URL} to a PostgreSQL address whose user may create databases, \
             e.g. postgres://postgres@127.0.0.1:5432/postgres"
        )
    });
    DatabaseUrl::parse(&value).unwrap_or_else(|error| panic!("{ADMIN_URL}: {error}"))
}

fn unique_name() -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.subsec_nanos())
        .unwrap_or_default();
    format!(
        "astrum_test_{}_{}_{nanos}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    )
}

use postgres::{Client, NoTls};

const ADMIN_PG_CONN: &str = "host=127.0.0.1 port=5432 user=postgres dbname=postgres connect_timeout=2";

/// 隔离临时 PostgreSQL 测试库，退出作用域时无条件清理。
pub struct TempPgDatabase {
    pub db_name: String,
    pub pg_url: String,
}

impl TempPgDatabase {
    pub fn try_create() -> Option<Self> {
        let admin_url = std::env::var("AGENT_BODY_TEST_PG_ADMIN_URL")
            .unwrap_or_else(|_| ADMIN_PG_CONN.to_string());
        let mut admin = match Client::connect(&admin_url, NoTls) {
            Ok(c) => c,
            Err(err) => {
                if std::env::var("AGENT_BODY_REQUIRE_PG").as_deref() == Ok("1") {
                    panic!("AGENT_BODY_REQUIRE_PG=1 但 PostgreSQL 不可达: {}", err);
                }
                eprintln!(
                    "[SKIP][PG] PostgreSQL unreachable: {} (set AGENT_BODY_REQUIRE_PG=1 to fail closed)",
                    err
                );
                return None;
            }
        };
        let suffix = uuid::Uuid::new_v4().simple().to_string();
        let db_name = format!("ab_pg_test_{}_{}", std::process::id(), &suffix[..8]);
        admin
            .batch_execute(&format!("CREATE DATABASE {}", db_name))
            .expect("create isolated temporary pg test database");
        let pg_cfg: postgres::Config = admin_url
            .parse()
            .expect("parse AGENT_BODY_TEST_PG_ADMIN_URL");
        let host = match pg_cfg.get_hosts().first() {
            Some(postgres::config::Host::Tcp(h)) => h.as_str(),
            #[cfg(unix)]
            Some(postgres::config::Host::Unix(p)) => p.to_str().unwrap_or("127.0.0.1"),
            None => "127.0.0.1",
        };
        let port = pg_cfg.get_ports().first().copied().unwrap_or(5432);
        let user = pg_cfg.get_user().unwrap_or("postgres");
        let mut pg_url = format!(
            "host={} port={} user={} dbname={} connect_timeout=5",
            host, port, user, db_name
        );
        if let Some(pw) = pg_cfg.get_password().and_then(|b| std::str::from_utf8(b).ok()) {
            let escaped = pw.replace('\\', "\\\\").replace('\'', "\\'");
            pg_url.push_str(&format!(" password='{}'", escaped));
        }
        Some(Self { db_name, pg_url })
    }
}

impl Drop for TempPgDatabase {
    fn drop(&mut self) {
        let admin_url = std::env::var("AGENT_BODY_TEST_PG_ADMIN_URL")
            .unwrap_or_else(|_| ADMIN_PG_CONN.to_string());
        if let Ok(mut admin) = Client::connect(&admin_url, NoTls) {
            let drop_sql = format!("DROP DATABASE IF EXISTS {} WITH (FORCE)", self.db_name);
            let _ = admin.batch_execute(&drop_sql);
        }
    }
}

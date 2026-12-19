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
        let pg_url = format!(
            "host=127.0.0.1 port=5432 user=postgres dbname={} connect_timeout=5",
            db_name
        );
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

#[cfg(not(feature = "embedded-decks"))]
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use crate::web::http::{HttpResponse, StatusCode};

pub static INDEX_HTML: &str = include_str!("index.html");
pub static STYLE_CSS: &str = include_str!("style.css");
pub static THEME_INIT_JS: &str = r#"try {
  var savedTheme = localStorage.getItem("agent_body_ui_theme") || "light";
  document.documentElement.setAttribute("data-theme", savedTheme === "dark" ? "dark" : "light");
} catch (e) {}
"#;
pub static JS_CORE: &str = include_str!("js/01_core.js");
pub static JS_TOPOLOGY_FACTS: &str = include_str!("js/02_topology_facts.js");
pub static JS_LOCKS_ECO_GOV: &str = include_str!("js/03_locks_eco_gov.js");
pub static JS_DEMO_BENCH_AUDIT: &str = include_str!("js/04_demo_bench_audit.js");
pub static JS_BODY: &str = include_str!("js/05_body.js");
pub static JS_ACTIVE_SESSIONS: &str = include_str!("js/06_active_sessions.js");
pub static JS_FACT_MANUAL: &str = include_str!("js/07_fact_manual.js");
pub static JS_MEMORY_OVERRIDE: &str = include_str!("js/08_memory_override.js");
pub static JS_MEMORY_GOVERNANCE: &str = include_str!("js/09_memory_governance.js");
pub static JS_FDE_ROLES: &str = include_str!("js/10_fde_roles.js");
pub static JS_WORKFORCE: &str = include_str!("js/11_workforce.js");
pub static JS_WORKFORCE_FLEET: &str = include_str!("js/12_workforce_fleet.js");
pub static JS_FDE_ONBOARDING: &str = include_str!("js/13_fde_onboarding.js");
pub static JS_WORKFORCE_REVIEWS: &str = include_str!("js/14_workforce_reviews.js");
pub static JS_FDE_WORKBENCH: &str = include_str!("js/15_fde_workbench.js");
pub static JS_WORKFORCE_PERSONAS: &str = include_str!("js/16_workforce_personas.js");
pub static JS_ISSUE_FLYWHEEL: &str = include_str!("js/17_issue_flywheel.js");
pub static JS_CONSCIOUSNESS: &str = include_str!("js/18_consciousness.js");

pub fn app_js() -> &'static str {
    static JS_BUNDLE: OnceLock<String> = OnceLock::new();
    JS_BUNDLE.get_or_init(|| {
        [
            JS_CORE,
            JS_TOPOLOGY_FACTS,
            JS_LOCKS_ECO_GOV,
            JS_DEMO_BENCH_AUDIT,
            JS_BODY,
            JS_ACTIVE_SESSIONS,
            JS_FACT_MANUAL,
            JS_MEMORY_OVERRIDE,
            JS_MEMORY_GOVERNANCE,
            JS_FDE_ROLES,
            JS_WORKFORCE,
            JS_WORKFORCE_FLEET,
            JS_FDE_ONBOARDING,
            JS_WORKFORCE_REVIEWS,
            JS_FDE_WORKBENCH,
            JS_WORKFORCE_PERSONAS,
            JS_ISSUE_FLYWHEEL,
            JS_CONSCIOUSNESS,
        ]
        .join("\n")
    })
}

pub fn serve_index() -> HttpResponse {
    HttpResponse::html(INDEX_HTML)
}
pub fn serve_css() -> HttpResponse {
    HttpResponse::css(STYLE_CSS)
}
pub fn serve_js() -> HttpResponse {
    HttpResponse::js(app_js())
}
pub fn serve_theme_init_js() -> HttpResponse {
    HttpResponse::js(THEME_INIT_JS)
}

#[cfg(feature = "embedded-decks")]
pub static DECK_HTML: &str = include_str!("../../../presentation/agent-body-deck.html");
#[cfg(feature = "embedded-decks")]
pub static PRESENTATION_HTML: &str = include_str!("../../../presentation/presentation.html");

fn is_safe_deck_filename(filename: &str) -> bool {
    !filename.is_empty()
        && !filename.contains('/')
        && !filename.contains('\\')
        && !filename.contains("..")
        && filename.ends_with(".html")
}

/// 按安全白名单从内嵌资源（`--features embedded-decks`）或磁盘候选路径加载演说 HTML。
/// 磁盘查找顺序（位置无关，无编译期路径硬编码）：
/// 1. `AGENT_BODY_DECKS_DIR/<filename>`
/// 2. `<current_exe_dir>/presentation/<filename>`
/// 3. `<current_exe_dir>/../share/agent-body/presentation/<filename>`
/// 4. `./presentation/<filename>`
/// 5. `<effective_data_dir>/presentation/<filename>`
pub fn load_deck_html(filename: &str) -> Option<String> {
    if !is_safe_deck_filename(filename) {
        return None;
    }

    #[cfg(feature = "embedded-decks")]
    {
        match filename {
            "agent-body-deck.html" => Some(DECK_HTML.to_string()),
            "presentation.html" => Some(PRESENTATION_HTML.to_string()),
            _ => None,
        }
    }

    #[cfg(not(feature = "embedded-decks"))]
    {
        let mut candidates: Vec<PathBuf> = Vec::with_capacity(5);
        if let Ok(dir) = std::env::var("AGENT_BODY_DECKS_DIR") {
            let trimmed = dir.trim();
            if !trimmed.is_empty() {
                candidates.push(Path::new(trimmed).join(filename));
            }
        }
        if let Ok(exe) = std::env::current_exe() {
            if let Some(exe_dir) = exe.parent() {
                candidates.push(exe_dir.join("presentation").join(filename));
                candidates.push(
                    exe_dir
                        .join("..")
                        .join("share")
                        .join("agent-body")
                        .join("presentation")
                        .join(filename),
                );
            }
        }
        candidates.push(Path::new("presentation").join(filename));
        candidates.push(crate::config::effective_data_dir().join("presentation").join(filename));
        for path in candidates {
            if path.is_file() {
                if let Ok(content) = std::fs::read_to_string(&path) {
                    return Some(content);
                }
            }
        }
        None
    }
}

fn deck_not_found_response(filename: &str) -> HttpResponse {
    #[cfg(not(feature = "embedded-decks"))]
    let data_deck_dir = crate::config::effective_data_dir()
        .join("presentation")
        .display()
        .to_string();
    #[cfg(feature = "embedded-decks")]
    let data_deck_dir = String::from("(embedded-decks enabled)");
    let body = format!(
        "<!DOCTYPE html><html lang=\"zh-CN\"><head><meta charset=\"utf-8\"><title>404 - Deck Not Found</title></head><body style=\"font-family:sans-serif;padding:2rem;line-height:1.6\"><h2>404 未找到演说文件：{filename}</h2><p>默认构建已剥离内嵌演说 HTML 以瘦身二进制（~759 KiB）。请按以下任一方式提供：</p><ul><li>设置环境变量 <code>AGENT_BODY_DECKS_DIR=/path/to/presentation</code></li><li>将文件放入 <code>{data_deck_dir}/{filename}</code></li><li>或使用 <code>cargo build --features embedded-decks</code> 重新编译</li></ul></body></html>"
    );
    HttpResponse::new(StatusCode::NOT_FOUND)
        .header("Content-Type", "text/html; charset=utf-8")
        .header("Cache-Control", "no-cache, no-store, must-revalidate")
        .body_str(&body)
}

pub fn serve_deck() -> HttpResponse {
    match load_deck_html("agent-body-deck.html") {
        Some(html) => HttpResponse::html(&html),
        None => deck_not_found_response("agent-body-deck.html"),
    }
}

pub fn serve_presentation() -> HttpResponse {
    match load_deck_html("presentation.html") {
        Some(html) => HttpResponse::html(&html),
        None => deck_not_found_response("presentation.html"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_load_deck_html_rejects_path_traversal() {
        assert!(load_deck_html("../secret.html").is_none());
        assert!(load_deck_html("sub/deck.html").is_none());
        assert!(load_deck_html("..\\deck.html").is_none());
        assert!(load_deck_html("notes.txt").is_none());
        assert!(load_deck_html("").is_none());
    }

    #[test]
    fn test_load_deck_html_missing_returns_none() {
        let missing = "definitely-missing-deck-file-n2b.html";
        assert!(load_deck_html(missing).is_none());
        let resp = deck_not_found_response(missing);
        assert_eq!(resp.status, StatusCode::NOT_FOUND);
        let text = String::from_utf8(resp.body).expect("utf8");
        assert!(text.contains("AGENT_BODY_DECKS_DIR"));
        assert!(text.contains("embedded-decks"));
    }

    #[cfg(not(feature = "embedded-decks"))]
    #[test]
    fn test_load_deck_html_reads_from_env_dir() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let name = "agent-body-test-deck-n2b.html";
        std::fs::write(tmp.path().join(name), "<html>ok-deck</html>").expect("write deck");
        let prev = std::env::var_os("AGENT_BODY_DECKS_DIR");
        std::env::set_var("AGENT_BODY_DECKS_DIR", tmp.path());
        let loaded = load_deck_html(name);
        match prev {
            Some(v) => std::env::set_var("AGENT_BODY_DECKS_DIR", v),
            None => std::env::remove_var("AGENT_BODY_DECKS_DIR"),
        }
        assert_eq!(loaded.as_deref(), Some("<html>ok-deck</html>"));
    }
}

use std::fs;
use std::path::Path;

use serde_json::Value;

use crate::config::{Config, RuntimeMode};

use super::{CheckCategory, CheckItem, CheckStatus, PreflightChecker, PreflightReport};

const AUDIT_CHAIN_WARN_BYTES: u64 = 64 * 1024 * 1024;
const SHADOW_AB_RATE_WARN: f64 = 0.5;

fn extract_hook_binary(cmd: &str) -> &str {
    let trimmed = cmd.trim();
    if let Some((prefix, _)) = trimmed.split_once(" hooks ") {
        prefix.trim().trim_matches('"').trim_matches('\'')
    } else {
        trimmed
            .split_whitespace()
            .next()
            .unwrap_or("")
            .trim_matches('"')
            .trim_matches('\'')
    }
}

fn collect_hook_entries(event_val: &Value, nested_hooks: bool) -> Vec<&Value> {
    let Some(arr) = event_val.as_array() else {
        return Vec::new();
    };
    if !nested_hooks {
        return arr.iter().collect();
    }
    let mut out = Vec::new();
    for matcher_block in arr {
        if let Some(hooks) = matcher_block.get("hooks").and_then(|v| v.as_array()) {
            out.extend(hooks.iter());
        }
    }
    out
}

impl PreflightChecker {
    /// 检查宿主机 `~/.gemini/config/hooks.json` 是否存在配置漂移
    pub(super) fn check_agy_hooks_drift(report: &mut PreflightReport) {
        let Some(home) = std::env::var_os("HOME").filter(|s| !s.is_empty()) else {
            return;
        };
        Self::check_agy_hooks_drift_at(report, Path::new(&home));
    }

    pub(crate) fn check_agy_hooks_drift_at(report: &mut PreflightReport, home_dir: &Path) {
        let hooks_path = home_dir.join(".gemini/config/hooks.json");
        if !hooks_path.is_file() {
            report.add(CheckItem {
                name: "AGY 全局 Hooks 配置".to_string(),
                category: CheckCategory::Optional,
                status: CheckStatus::Warn,
                message: format!(
                    "未检测到 {}，AGY 对话将不会自动挂载 agent-body 安全与记忆 Hook",
                    hooks_path.display()
                ),
                remedy: Some(
                    "执行 `agent-body hooks generate --client agy --out-dir ~ --force` 生成配置"
                        .to_string(),
                ),
            });
            return;
        }

        let raw = match fs::read_to_string(&hooks_path) {
            Ok(content) => content,
            Err(err) => {
                report.add(CheckItem {
                    name: "AGY 全局 Hooks 配置".to_string(),
                    category: CheckCategory::Optional,
                    status: CheckStatus::Warn,
                    message: format!("无法读取 {}: {}", hooks_path.display(), err),
                    remedy: Some("检查文件权限后重新生成 hooks.json".to_string()),
                });
                return;
            }
        };

        let parsed: Value = match serde_json::from_str(&raw) {
            Ok(v) => v,
            Err(err) => {
                report.add(CheckItem {
                    name: "AGY 全局 Hooks 配置".to_string(),
                    category: CheckCategory::Optional,
                    status: CheckStatus::Warn,
                    message: format!("{} JSON 解析失败: {}", hooks_path.display(), err),
                    remedy: Some(
                        "执行 `agent-body hooks generate --client agy --out-dir ~ --force` 修复"
                            .to_string(),
                    ),
                });
                return;
            }
        };

        let Some(agent_body) = parsed.get("agent-body") else {
            report.add(CheckItem {
                name: "AGY 全局 Hooks 配置".to_string(),
                category: CheckCategory::Optional,
                status: CheckStatus::Warn,
                message: format!("{} 缺少 `agent-body` 配置节点", hooks_path.display()),
                remedy: Some(
                    "执行 `agent-body hooks generate --client agy --out-dir ~ --force` 补齐"
                        .to_string(),
                ),
            });
            return;
        };

        if agent_body.get("enabled").and_then(|v| v.as_bool()) == Some(false) {
            report.add(CheckItem {
                name: "AGY 全局 Hooks 配置".to_string(),
                category: CheckCategory::Optional,
                status: CheckStatus::Warn,
                message: format!("{} 中 `agent-body.enabled` 为 false", hooks_path.display()),
                remedy: Some("将 enabled 改为 true 或重新生成 hooks.json".to_string()),
            });
            return;
        }

        let expected = [
            ("SessionStart", false, 5u64),
            ("PreToolUse", true, 5),
            ("PostToolUse", true, 5),
            ("PreInvocation", false, 2),
            ("Stop", false, 5),
        ];

        let mut issues = Vec::new();
        for (event, nested, min_timeout) in expected {
            let Some(ev_val) = agent_body.get(event) else {
                issues.push(format!("缺少事件 {}", event));
                continue;
            };
            let entries = collect_hook_entries(ev_val, nested);
            if entries.is_empty() {
                issues.push(format!("{} 未配置处理命令", event));
                continue;
            }
            for entry in entries {
                let cmd = entry.get("command").and_then(|v| v.as_str()).unwrap_or("");
                let bin = extract_hook_binary(cmd);
                if bin.is_empty() || !Path::new(bin).is_absolute() {
                    issues.push(format!("{} 使用相对路径命令 `{}`", event, bin));
                }
                if !cmd.contains("--client agy") && !cmd.contains("--client=agy") {
                    issues.push(format!("{} 缺少 `--client agy`", event));
                }
                let timeout = entry.get("timeout").and_then(|v| v.as_u64()).unwrap_or(0);
                if timeout < min_timeout {
                    issues.push(format!("{} timeout={}s 低于建议值 {}s", event, timeout, min_timeout));
                }
            }
        }

        if issues.is_empty() {
            report.add(CheckItem {
                name: "AGY 全局 Hooks 配置".to_string(),
                category: CheckCategory::Optional,
                status: CheckStatus::Pass,
                message: format!("{} 配置完整、绝对路径且参数对齐", hooks_path.display()),
                remedy: None,
            });
        } else {
            let preview: Vec<&str> = issues.iter().take(4).map(|s| s.as_str()).collect();
            report.add(CheckItem {
                name: "AGY 全局 Hooks 配置".to_string(),
                category: CheckCategory::Optional,
                status: CheckStatus::Warn,
                message: format!(
                    "检测到 {} 处配置漂移（共 {} 项）: {}",
                    preview.len(),
                    issues.len(),
                    preview.join("; ")
                ),
                remedy: Some(
                    "执行 `agent-body hooks generate --client agy --out-dir ~ --force` 刷新"
                        .to_string(),
                ),
            });
        }
    }

    /// 检查运行模式采样与审计链账本磁盘开销
    pub(crate) fn check_runtime_overhead_health(
        report: &mut PreflightReport,
        data_dir: &Path,
        config: &Config,
    ) {
        let mode = config.effective_runtime_mode();
        let sample_rate = config.runtime.ab_sample_rate;
        let audit_path = data_dir.join("audit_chain.jsonl");
        let audit_bytes = fs::metadata(&audit_path).map(|m| m.len()).unwrap_or(0);
        let audit_mb = audit_bytes as f64 / (1024.0 * 1024.0);

        let high_shadow = mode == RuntimeMode::ShadowAb && sample_rate >= SHADOW_AB_RATE_WARN;
        let bloated_audit = audit_bytes >= AUDIT_CHAIN_WARN_BYTES;

        if high_shadow || bloated_audit {
            let mut reasons = Vec::new();
            if high_shadow {
                reasons.push(format!(
                    "当前处于 shadow_ab 模式且 ab_sample_rate={:.2}（>= {:.2}）会持续产生额外影子日志开销",
                    sample_rate, SHADOW_AB_RATE_WARN
                ));
            }
            if bloated_audit {
                reasons.push(format!(
                    "audit_chain.jsonl 已达 {:.1} MiB（>= 64 MiB）",
                    audit_mb
                ));
            }
            report.add(CheckItem {
                name: "运行态采样与审计开销".to_string(),
                category: CheckCategory::Optional,
                status: CheckStatus::Warn,
                message: reasons.join("；"),
                remedy: Some(
                    "日常使用建议在 ~/.agent-body/config.toml 中设置 mode = \"body_only\" 与 ab_sample_rate = 0.1，必要时归档审计账本"
                        .to_string(),
                ),
            });
        } else {
            report.add(CheckItem {
                name: "运行态采样与审计开销".to_string(),
                category: CheckCategory::Optional,
                status: CheckStatus::Pass,
                message: format!(
                    "mode={:?}, ab_sample_rate={:.2}, audit_chain.jsonl={:.2} MiB",
                    mode, sample_rate, audit_mb
                ),
                remedy: None,
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[test]
    fn test_agy_hooks_drift_detects_missing_stale_and_clean_configs() {
        let dir = TempDir::new().expect("tempdir");
        let mut r1 = PreflightReport::new();
        PreflightChecker::check_agy_hooks_drift_at(&mut r1, dir.path());
        assert_eq!(r1.items[0].status, CheckStatus::Warn);

        let cfg_dir = dir.path().join(".gemini/config");
        fs::create_dir_all(&cfg_dir).expect("mkdir");
        let hooks_file = cfg_dir.join("hooks.json");

        // 漂移：相对路径、缺 --client agy、timeout < 5
        fs::write(
            &hooks_file,
            r#"{
              "agent-body": {
                "enabled": true,
                "SessionStart": [{"type": "command", "command": "agent-body hooks bridge session_start", "timeout": 3}],
                "PreToolUse": [{"matcher": "run_command", "hooks": [{"type": "command", "command": "agent-body hooks bridge pre_tool", "timeout": 3}]}],
                "PostToolUse": [{"matcher": "run_command", "hooks": [{"type": "command", "command": "agent-body hooks bridge post_tool", "timeout": 3}]}],
                "PreInvocation": [{"type": "command", "command": "agent-body hooks bridge pre_invocation", "timeout": 1}],
                "Stop": [{"type": "command", "command": "agent-body hooks bridge stop", "timeout": 3}]
              }
            }"#,
        )
        .expect("write stale");
        let mut r2 = PreflightReport::new();
        PreflightChecker::check_agy_hooks_drift_at(&mut r2, dir.path());
        assert_eq!(r2.items[0].status, CheckStatus::Warn);
        assert!(r2.items[0].message.contains("漂移"));

        // 现代干净配置
        fs::write(
            &hooks_file,
            r#"{
              "agent-body": {
                "enabled": true,
                "SessionStart": [{"type": "command", "command": "/usr/local/bin/agent-body hooks bridge session_start --client agy", "timeout": 5}],
                "PreToolUse": [{"matcher": "run_command", "hooks": [{"type": "command", "command": "/usr/local/bin/agent-body hooks bridge pre_tool --client agy", "timeout": 5}]}],
                "PostToolUse": [{"matcher": "run_command", "hooks": [{"type": "command", "command": "/usr/local/bin/agent-body hooks bridge post_tool --client agy", "timeout": 5}]}],
                "PreInvocation": [{"type": "command", "command": "/usr/local/bin/agent-body hooks bridge pre_invocation --client agy", "timeout": 2}],
                "Stop": [{"type": "command", "command": "/usr/local/bin/agent-body hooks bridge stop --client agy", "timeout": 5}]
              }
            }"#,
        )
        .expect("write clean");
        let mut r3 = PreflightReport::new();
        PreflightChecker::check_agy_hooks_drift_at(&mut r3, dir.path());
        assert_eq!(r3.items[0].status, CheckStatus::Pass, "{:?}", r3.items[0]);
    }

    #[test]
    fn test_runtime_overhead_health_warns_on_high_shadow_ab() {
        let dir = TempDir::new().expect("tempdir");
        let mut cfg = Config::default();
        let prev = Config::set_test_runtime_mode_override(Some(RuntimeMode::ShadowAb));
        cfg.runtime.ab_sample_rate = 1.0;

        let mut r1 = PreflightReport::new();
        PreflightChecker::check_runtime_overhead_health(&mut r1, dir.path(), &cfg);
        assert_eq!(r1.items[0].status, CheckStatus::Warn);

        Config::set_test_runtime_mode_override(Some(RuntimeMode::BodyOnly));
        let mut r2 = PreflightReport::new();
        PreflightChecker::check_runtime_overhead_health(&mut r2, dir.path(), &cfg);
        Config::set_test_runtime_mode_override(prev);
        assert_eq!(r2.items[0].status, CheckStatus::Pass);
    }
}

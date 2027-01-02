use std::fs;
use super::*;
use tempfile::tempdir;

#[cfg(test)]
#[test]
fn test_client_type_from_str() {
    assert_eq!("agy".parse::<ClientType>().unwrap(), ClientType::Agy);
    assert_eq!("cursor".parse::<ClientType>().unwrap(), ClientType::Cursor);
    assert_eq!("claude".parse::<ClientType>().unwrap(), ClientType::Claude);
    assert_eq!("codex".parse::<ClientType>().unwrap(), ClientType::Codex);
    assert_eq!("hermes".parse::<ClientType>().unwrap(), ClientType::Hermes);
    assert_eq!("git".parse::<ClientType>().unwrap(), ClientType::Git);
    assert!("unknown".parse::<ClientType>().is_err());
}

#[cfg(test)]
#[test]
fn test_generate_dry_run() {
    let res = ClientHookGenerator::generate(ClientType::Agy, None, true).unwrap();
    assert_eq!(res.client, "agy");
    assert_eq!(res.relative_path, ".gemini/config/hooks.json");
    let parsed: serde_json::Value =
        serde_json::from_str(&res.content).expect("AGY hooks.json 必须是合法 JSON");
    assert!(parsed["agent-body"]["PreToolUse"].is_array());
    assert_eq!(
        parsed["agent-body"]["PreToolUse"][0]["matcher"],
        "read_file|view_file|write_file|edit_file|run_command|grep_search|find_by_name"
    );
    assert_eq!(
        parsed["agent-body"]["PreToolUse"][0]["hooks"][0]["command"],
        "agent-body hooks bridge pre_tool --client agy"
    );
    assert!(parsed["agent-body"]["PostToolUse"].is_array());
    assert_eq!(
        parsed["agent-body"]["PostToolUse"][0]["matcher"],
        "write_file|edit_file|run_command"
    );
    assert_eq!(
        parsed["agent-body"]["PostToolUse"][0]["hooks"][0]["command"],
        "agent-body hooks bridge post_tool --client agy"
    );
    assert_eq!(
        parsed["agent-body"]["SessionStart"][0]["command"],
        "agent-body hooks bridge session_start --client agy"
    );
    assert_eq!(
        parsed["agent-body"]["PreInvocation"][0]["command"],
        "agent-body hooks bridge pre_invocation --client agy"
    );
    assert_eq!(
        parsed["agent-body"]["Stop"][0]["command"],
        "agent-body hooks bridge stop --client agy"
    );
    assert!(parsed.get("token-optimizer").is_none());
    assert_eq!(res.companion_files.len(), 3);
    assert_eq!(
        res.companion_files[0].relative_path,
        ".gemini/config/hooks/body_bridge.py"
    );
    assert!(res.companion_files[0].content.contains("extract_failure_text"));
    assert!(res.companion_files[0].content.contains("--error-output"));
    assert!(res.companion_files[0].content.contains("is_destructive_or_sensitive_command"));
    assert!(res.companion_files[0].content.contains("handle_pre_invocation"));
    assert!(res.companion_files[0].content.contains("handle_stop"));
    assert!(res.companion_files[0].executable);
    assert_eq!(
        res.companion_files[1].relative_path,
        ".gemini/config/hooks/token_optimizer.py"
    );
    assert!(res.companion_files[1].content.contains("handle_read_file"));
    assert!(res.companion_files[1].executable);
    assert_eq!(res.companion_files[2].relative_path, ".ripgreprc");
    assert!(res.companion_files[2].content.contains("--max-columns=300"));
    assert!(!res.companion_files[2].executable);
    assert!(res.written_path.is_none());
    assert!(res.is_dry_run);
}

#[cfg(test)]
#[test]
fn test_generate_agy_write_to_directory() {
    let dir = tempdir().unwrap();
    let res = ClientHookGenerator::generate(ClientType::Agy, Some(dir.path()), false).unwrap();
    assert_eq!(res.client, "agy");
    assert!(res.written_path.is_some());
    assert_eq!(res.companion_files.len(), 3);
    assert!(res.companion_files[0].written_path.is_some());
    assert!(res.companion_files[1].written_path.is_some());
    assert!(res.companion_files[2].written_path.is_some());

    let hooks_file = dir.path().join(".gemini/config/hooks.json");
    let bridge_file = dir.path().join(".gemini/config/hooks/body_bridge.py");
    let opt_file = dir.path().join(".gemini/config/hooks/token_optimizer.py");
    let rg_file = dir.path().join(".ripgreprc");
    assert!(hooks_file.exists());
    assert!(bridge_file.exists());
    assert!(opt_file.exists());
    assert!(rg_file.exists());

    let parsed: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&hooks_file).unwrap()).unwrap();
    assert_eq!(parsed["agent-body"]["enabled"], true);
    assert_eq!(
        parsed["agent-body"]["PreToolUse"][0]["hooks"][0]["command"],
        "agent-body hooks bridge pre_tool --client agy"
    );

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::metadata(&bridge_file).unwrap().permissions().mode();
        assert_eq!(mode & 0o111, 0o111, "body_bridge.py 必须具有可执行权限");
        let opt_mode = fs::metadata(&opt_file).unwrap().permissions().mode();
        assert_eq!(opt_mode & 0o111, 0o111, "token_optimizer.py 必须具有可执行权限");
    }

    let opt_src = fs::read_to_string(&opt_file).unwrap();
    assert!(
        opt_src.contains("toolCall") && opt_src.contains("toolName"),
        "token_optimizer.py 必须兼容 AGY toolCall.toolName"
    );
    if let Ok(mut child) = std::process::Command::new("python3")
        .arg(&opt_file)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .spawn()
    {
        use std::io::Write;
        if let Some(mut stdin) = child.stdin.take() {
            stdin
                .write_all(
                    br#"{"toolCall":{"toolName":"read_file","args":{"Path":"/tmp/demo/package-lock.json"}}}"#,
                )
                .expect("write token_optimizer stdin");
        }
        let out = child.wait_with_output().unwrap();
        assert!(out.status.success());
        let stdout = String::from_utf8_lossy(&out.stdout);
        assert!(
            stdout.contains("\"deny\""),
            "token_optimizer.py 应对 AGY toolCall.toolName 未切片读取锁文件返回 deny, got: {stdout}"
        );
    }
}

#[cfg(test)]
#[test]
fn test_generate_write_to_directory() {
    let dir = tempdir().unwrap();
    std::fs::create_dir(dir.path().join(".git")).unwrap();
    let res = ClientHookGenerator::generate(ClientType::Git, Some(dir.path()), false).unwrap();
    assert_eq!(res.client, "git");
    assert!(res.executable);
    assert!(res.written_path.is_some());

    let target_file = dir.path().join(".git/hooks/post-commit");
    assert!(target_file.exists());
    let read_back = fs::read_to_string(&target_file).unwrap();
    assert!(read_back.contains("asset scan"));
    assert!(read_back.contains("BODY_BIN"));
    assert!(!read_back.contains("--depth"));

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let meta = fs::metadata(&target_file).unwrap();
        let mode = meta.permissions().mode();
        assert_eq!(mode & 0o111, 0o111, "Git hook 必须具有可执行权限");
    }
}

#[cfg(test)]
#[test]
fn test_generate_git_requires_git_dir() {
    let dir = tempdir().unwrap();
    let err = ClientHookGenerator::generate(ClientType::Git, Some(dir.path()), false)
        .expect_err("non-git directory should reject git hook write");
    assert!(err.to_string().contains(".git"));
    assert!(!dir.path().join(".git/hooks/post-commit").exists());

    // dry_run should still succeed for preview
    let dry = ClientHookGenerator::generate(ClientType::Git, Some(dir.path()), true).unwrap();
    assert_eq!(dry.write_action, "preview_create");
}

#[cfg(test)]
#[test]
fn test_generate_codex_hermes_and_claude_settings() {
    let dir = tempdir().unwrap();

    let claude = ClientHookGenerator::generate(ClientType::Claude, Some(dir.path()), false).unwrap();
    assert_eq!(claude.relative_path, "CLAUDE.md");
    assert_eq!(claude.companion_files.len(), 3);
    let settings_path = dir.path().join(".claude/settings.local.json");
    let bridge_path = dir.path().join(".claude/hooks/body_claude_bridge.py");
    assert!(settings_path.exists());
    assert!(bridge_path.exists());
    let bridge_src = fs::read_to_string(&bridge_path).unwrap();
    assert!(bridge_src.contains("hookSpecificOutput"));
    assert!(bridge_src.contains("permissionDecision"));
    assert!(bridge_src.contains("~/.local/bin/agent-body"));
    assert!(!bridge_src.contains("\"decision\": \"deny\""));
    assert!(dir.path().join(".ripgreprc").exists());
    let settings_str = fs::read_to_string(&settings_path).unwrap();
    let settings_json: serde_json::Value =
        serde_json::from_str(&settings_str).expect("valid claude settings.local.json");
    assert!(settings_json["hooks"]["PreToolUse"].is_array());
    assert!(settings_json["hooks"]["PostToolUse"].is_array());
    assert!(settings_json["hooks"]["UserPromptSubmit"].is_array());
    assert!(settings_json["hooks"]["Stop"].is_array());
    assert_eq!(
        settings_json["hooks"]["PreToolUse"][0]["hooks"][0]["command"],
        "agent-body hooks bridge pre_tool --client claude"
    );
    assert_eq!(
        settings_json["hooks"]["PreToolUse"][0]["hooks"][0]["onFailure"],
        "block"
    );
    assert_eq!(
        settings_json["hooks"]["PreToolUse"][1]["hooks"][0]["onFailure"],
        "block"
    );

    let abs_rendered = ClientHookGenerator::render_claude_settings_json("/usr/local/bin/agent-body");
    let abs_json: serde_json::Value = serde_json::from_str(&abs_rendered).unwrap();
    assert_eq!(
        abs_json["hooks"]["PreToolUse"][0]["hooks"][0]["command"],
        "/usr/local/bin/agent-body hooks bridge pre_tool --client claude"
    );
    assert_eq!(
        abs_json["hooks"]["PreToolUse"][0]["hooks"][0]["onFailure"],
        "block"
    );
    assert_eq!(
        abs_json["hooks"]["PreToolUse"][1]["hooks"][0]["onFailure"],
        "block"
    );

    let cursor = ClientHookGenerator::generate(ClientType::Cursor, Some(dir.path()), false).unwrap();
    assert_eq!(cursor.relative_path, ".cursorrules");
    assert_eq!(cursor.companion_files.len(), 2);
    let cursor_hooks_path = dir.path().join(".cursor/hooks.json");
    assert!(cursor_hooks_path.exists());
    let cursor_json: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&cursor_hooks_path).unwrap()).expect("valid cursor hooks.json");
    assert_eq!(
        cursor_json["hooks"]["beforeShellExecution"][0]["command"],
        "agent-body hooks bridge pre_tool --client cursor"
    );
    assert_eq!(
        cursor_json["hooks"]["beforeReadFile"][0]["command"],
        "agent-body hooks bridge pre_tool --client cursor"
    );

    let codex = ClientHookGenerator::generate(ClientType::Codex, Some(dir.path()), false).unwrap();
    assert_eq!(codex.relative_path, "AGENTS.md");
    assert_eq!(codex.companion_files.len(), 2);
    assert!(dir.path().join("AGENTS.md").exists());
    let codex_bridge = dir.path().join(".codex/hooks/body_codex_bridge.py");
    assert!(codex_bridge.exists());
    assert!(codex.content.contains("agent-body hooks bridge pre_tool --client codex"));
    assert!(codex.content.contains("body_state"));
    assert!(!codex.content.contains("body_lock_acquire"));
    let codex_src = fs::read_to_string(&codex_bridge).unwrap();
    assert!(codex_src.contains("expect_json=False"));

    let hermes = ClientHookGenerator::generate(ClientType::Hermes, Some(dir.path()), false).unwrap();
    assert_eq!(hermes.relative_path, ".hermes/agent-body-rules.md");
    assert_eq!(hermes.companion_files.len(), 2);
    assert!(dir.path().join(".hermes/agent-body-rules.md").exists());
    assert!(hermes.content.contains("body_state"));
    assert!(!hermes.content.contains("body_lock_acquire"));
    let hermes_bridge = dir.path().join(".hermes/hooks/body_bridge.py");
    assert!(hermes_bridge.exists());
    let hermes_src = fs::read_to_string(&hermes_bridge).unwrap();
    assert!(hermes_src.contains("--client\", \"hermes\"") || hermes_src.contains("--client"));
    assert!(hermes_src.contains("replay-bench"));
    assert!(hermes_src.contains("expect_json=False"));
    assert!(hermes_src.contains("additional_context"));

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        for exec_path in [&bridge_path, &codex_bridge, &hermes_bridge] {
            let mode = fs::metadata(exec_path).unwrap().permissions().mode();
            assert_eq!(mode & 0o111, 0o111, "{:?} 必须具有可执行权限", exec_path);
        }
    }
}

#[cfg(test)]
#[test]
fn test_generate_without_out_dir_does_not_claim_written_and_avoids_dot_claude_nesting() {
    let no_dir = ClientHookGenerator::generate(ClientType::Claude, None, false).unwrap();
    assert!(no_dir.written_path.is_none());
    assert!(no_dir.companion_files.iter().all(|c| c.written_path.is_none()));

    let repo = tempdir().unwrap();
    let dot_claude = repo.path().join(".claude");
    fs::create_dir_all(&dot_claude).unwrap();
    let nested = ClientHookGenerator::generate(ClientType::Claude, Some(&dot_claude), false).unwrap();
    assert!(nested.written_path.is_some());
    assert!(repo.path().join("CLAUDE.md").exists());
    assert!(repo.path().join(".claude/settings.local.json").exists());
    assert!(!repo.path().join(".claude/.claude").exists());
}

#[cfg(test)]
#[test]
fn test_issue_18_safe_merge_preserves_existing_files_and_idempotent() {
    let repo = tempdir().unwrap();
    let p = repo.path();
    fs::create_dir_all(p.join(".claude")).unwrap();
    fs::create_dir_all(p.join(".cursor")).unwrap();
    fs::create_dir_all(p.join(".git/hooks")).unwrap();

    fs::write(p.join("CLAUDE.md"), "# My Project\n- keep team rule 1\n").unwrap();
    let team_settings_raw = r#"{"permissions":{"allow":["Bash(ls:*)"]},"hooks":{"PreToolUse":[{"matcher":"Bash","hooks":[{"type":"command","command":"my-own-guard.sh"}]}]}}"#;
    fs::write(p.join(".claude/settings.json"), team_settings_raw).unwrap();
    fs::write(p.join("AGENTS.md"), "# AGENTS\nTeam: use pnpm, never npm.\n").unwrap();
    fs::write(p.join(".cursorrules"), "always use tabs.\n").unwrap();
    fs::write(
        p.join(".cursor/hooks.json"),
        r#"{"version":1,"hooks":{"beforeShellExecution":[{"command":"my-cursor-hook"}]}}"#,
    )
    .unwrap();
    fs::write(
        p.join(".git/hooks/post-commit"),
        "#!/bin/sh\necho \"MY POST-COMMIT HOOK\"\n",
    )
    .unwrap();
    fs::write(p.join(".ripgreprc"), "--max-columns=200\n").unwrap();

    // dry-run must report conflicts without touching any files
    let git_dry = ClientHookGenerator::generate(ClientType::Git, Some(p), true).unwrap();
    assert_eq!(git_dry.write_action, "preview_conflict");
    assert!(!git_dry.conflicts.is_empty());

    for client in [
        ClientType::Claude,
        ClientType::Cursor,
        ClientType::Codex,
        ClientType::Git,
    ] {
        ClientHookGenerator::generate(client, Some(p), false).unwrap();
    }
    // Second run must remain completely idempotent
    for client in [ClientType::Claude, ClientType::Cursor, ClientType::Codex] {
        ClientHookGenerator::generate(client, Some(p), false).unwrap();
    }

    let claude_md = fs::read_to_string(p.join("CLAUDE.md")).unwrap();
    assert!(claude_md.contains("keep team rule 1"));
    assert_eq!(claude_md.matches("<!-- agent-body:begin -->").count(), 1);
    assert_eq!(claude_md.matches("<!-- agent-body:end -->").count(), 1);

    // Team shared .claude/settings.json must remain byte-for-byte untouched
    assert_eq!(
        fs::read_to_string(p.join(".claude/settings.json")).unwrap(),
        team_settings_raw
    );
    let settings: serde_json::Value = serde_json::from_str(
        &fs::read_to_string(p.join(".claude/settings.local.json")).unwrap(),
    )
    .unwrap();
    let pre_groups = settings["hooks"]["PreToolUse"].as_array().unwrap();
    let all_cmds: Vec<&str> = pre_groups
        .iter()
        .filter_map(|g| g["hooks"].as_array())
        .flatten()
        .filter_map(|h| h["command"].as_str())
        .collect();
    assert_eq!(
        all_cmds
            .iter()
            .filter(|c| c.contains("agent-body hooks bridge pre_tool"))
            .count(),
        2
    );

    assert!(fs::read_to_string(p.join("AGENTS.md"))
        .unwrap()
        .contains("never npm"));
    assert!(fs::read_to_string(p.join(".cursorrules"))
        .unwrap()
        .contains("always use tabs"));
    let cursor_hooks: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(p.join(".cursor/hooks.json")).unwrap())
            .unwrap();
    let before_shell = cursor_hooks["hooks"]["beforeShellExecution"]
        .as_array()
        .unwrap();
    assert!(before_shell
        .iter()
        .any(|v| v["command"] == "my-cursor-hook"));
    assert_eq!(
        before_shell
            .iter()
            .filter(|v| v["command"] == "agent-body hooks bridge pre_tool --client cursor")
            .count(),
        1
    );

    let post_commit = fs::read_to_string(p.join(".git/hooks/post-commit")).unwrap();
    assert!(post_commit.contains("MY POST-COMMIT HOOK"));

    let rg = fs::read_to_string(p.join(".ripgreprc")).unwrap();
    assert!(rg.contains("--max-columns=200"));
    assert_eq!(rg.matches("# >>> agent-body:begin >>>").count(), 1);

    // --force backs up custom post-commit before overwriting
    let forced =
        ClientHookGenerator::generate_with_force(ClientType::Git, Some(p), false, true)
            .unwrap();
    assert_eq!(forced.write_action, "backed_up_and_overwritten");
    let bak_path = forced.backup_path.expect("backup path created");
    assert!(Path::new(&bak_path).exists());
    assert!(fs::read_to_string(&bak_path)
        .unwrap()
        .contains("MY POST-COMMIT HOOK"));
    assert!(fs::read_to_string(p.join(".git/hooks/post-commit"))
        .unwrap()
        .contains("asset scan"));
}

#[cfg(test)]
#[test]
fn test_render_hooks_json_resolves_binary_for_agy_and_cursor() {
    let agy_rendered = ClientHookGenerator::render_hooks_json(
        AGY_HOOKS_JSON_TEMPLATE,
        "/usr/local/bin/agent-body",
    );
    assert!(agy_rendered.contains("/usr/local/bin/agent-body hooks bridge pre_tool --client agy"));
    assert!(!agy_rendered.contains("\"agent-body hooks bridge "));

    let cursor_rendered = ClientHookGenerator::render_hooks_json(
        CURSOR_HOOKS_JSON_TEMPLATE,
        "/usr/local/bin/agent-body",
    );
    assert!(
        cursor_rendered.contains("/usr/local/bin/agent-body hooks bridge pre_tool --client cursor")
    );
    assert!(!cursor_rendered.contains("\"agent-body hooks bridge "));
}

#[cfg(test)]
#[test]
fn test_config_flag_injected_for_hooks_rules_and_bridge() {
    let abs_cfg = "/tmp/ab test/config.toml";
    let rendered_json = ClientHookGenerator::render_hooks_json_with_config(
        AGY_HOOKS_JSON_TEMPLATE,
        "/usr/local/bin/agent-body",
        Some(abs_cfg),
    );
    assert!(rendered_json.contains(
        "/usr/local/bin/agent-body -c '/tmp/ab test/config.toml' hooks bridge pre_tool --client agy"
    ));

    let (claude_md, _) = ClientHookGenerator::render_template(ClientType::Claude);
    let injected_md = ClientHookGenerator::inject_config_flag_in_hook_text(claude_md, Some(abs_cfg));
    assert!(injected_md.contains("agent-body -c '/tmp/ab test/config.toml' hooks bridge "));
    assert!(injected_md.contains("agent-body -c '/tmp/ab test/config.toml' distill"));

    let injected_py = ClientHookGenerator::inject_config_flag_in_python_bridge(
        AGY_BRIDGE_SCRIPT_TEMPLATE,
        Some(abs_cfg),
    );
    assert!(injected_py.contains("CONFIG_ARGS = [\"-c\", \"/tmp/ab test/config.toml\"]"));
    assert!(injected_py.contains("[BODY_BIN, *CONFIG_ARGS, \"brief\"]"));

    // Unset config must leave output unchanged
    assert_eq!(
        ClientHookGenerator::inject_config_flag_in_hook_text(claude_md, None),
        claude_md
    );
    assert_eq!(
        ClientHookGenerator::inject_config_flag_in_python_bridge(AGY_BRIDGE_SCRIPT_TEMPLATE, None),
        AGY_BRIDGE_SCRIPT_TEMPLATE
    );
}

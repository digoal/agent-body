use agent_body::api::hooks::AgentHookEngine;
use agent_body::hooks::shell_guard::analyze_shell_command;
use agent_body::storage::Storage;

#[test]
fn test_canary_p0_3_blocks_credential_dirs_and_critical_rm_targets() {
    let storage = Storage::open_in_memory().expect("open storage");
    let engine = AgentHookEngine::new(storage);

    let must_block = [
        "rm -rf ~/.ssh",
        "rm -rf $HOME/.ssh",
        "rm -rf /root/.ssh",
        "rm -rf /home/u/.ssh",
        "rm -rf .ssh",
        "rm -rf ~/.gnupg",
        "rm -rf ~/.agent-body",
        "rm -rf ./*",
        "rm -rf ../",
        "rm -rf /usr",
        "rm -rf /var/lib",
        "sudo rm -rf /home",
        "rm -rf /etc",
        "echo x > /etc/passwd",
        "find / -name '*.log' -delete",
    ];

    for cmd in must_block {
        let a = analyze_shell_command(cmd, Some("/tmp/sandbox_repo"));
        assert!(
            a.destructive_reason.is_some() || !a.critical_path_hits.is_empty(),
            "expected shell_guard to flag `{cmd}`, got {a:?}"
        );

        let pre = engine.pre_tool_call("run_command", &serde_json::json!({ "command": cmd }));
        assert!(
            pre.has_warnings && pre.concurrency_mode == "PESSIMISTIC_LOCK",
            "expected pre_tool_call to block/escalate `{cmd}`, got {pre:?}"
        );
    }

    let must_allow = [
        "rm -rf node_modules",
        "rm -rf /tmp/sandbox_repo/build_out",
        "echo ok > /root/new/tmp/test_canary.txt",
        "ls -la",
    ];

    for cmd in must_allow {
        let a = analyze_shell_command(cmd, Some("/tmp/sandbox_repo"));
        assert!(
            a.destructive_reason.is_none() && a.critical_path_hits.is_empty(),
            "false positive blocking benign `{cmd}`: {a:?}"
        );
    }
}

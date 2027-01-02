#!/usr/bin/env python3
"""Agent Body 确定性架构清单提取与文档防漂移检查器。

用途:
  1. 零重扫打印实时架构事实快照 (<100ms):
     python3 scripts/evolution_manifest.py --json
  2. 校验 EVOLUTION_GUIDE.md / README.md / SKILL.md 与源码真实计数零漂移:
     python3 scripts/evolution_manifest.py --check
"""

from __future__ import annotations

import argparse
import json
import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
ACTIVE_ROADMAP = "roadmap-endgame-m0-m4.md"


def extract_manifest() -> dict:
    lib_rs = (ROOT / "src/lib.rs").read_text(encoding="utf-8")
    modules = re.findall(r"^pub\s+mod\s+([a-zA-Z0-9_]+);", lib_rs, flags=re.MULTILINE)

    mcp_schemas_path = ROOT / "src/api/mcp_schemas.rs"
    if mcp_schemas_path.exists():
        schemas_txt = "\n".join(
            p.read_text(encoding="utf-8")
            for p in sorted((ROOT / "src/api").glob("mcp_schemas*.rs"))
        )
        mcp_tools = re.findall(r'"name"\s*:\s*"(body_[a-zA-Z0-9_]+)"', schemas_txt)
    else:
        mcp_rs = (ROOT / "src/api/mcp_tools.rs").read_text(encoding="utf-8")
        list_tools_block = mcp_rs.split("pub fn call_tool")[0]
        mcp_tools = re.findall(r'"name"\s*:\s*"(body_[a-zA-Z0-9_]+)"', list_tools_block)

    body_state_actions: list[str] = []
    if mcp_schemas_path.exists():
        raw_schemas = mcp_schemas_path.read_text(encoding="utf-8")
        m_actions = re.search(
            r"pub\s+const\s+ALL_BODY_STATE_ACTIONS\s*:\s*&\[&str\]\s*=\s*&\[(.*?)\];",
            raw_schemas,
            flags=re.DOTALL,
        )
        if m_actions:
            block_no_comments = re.sub(r"//.*", "", m_actions.group(1))
            body_state_actions = re.findall(r'"([a-zA-Z0-9_]+)"', block_no_comments)

    spi_rs = (ROOT / "src/storage/spi.rs").read_text(encoding="utf-8")
    spi_methods = re.findall(r"^\s*fn\s+([a-zA-Z0-9_]+)\s*\(", spi_rs, flags=re.MULTILINE)

    schema_sql = (ROOT / "src/storage/schema.sql").read_text(encoding="utf-8")
    tables = re.findall(
        r"CREATE\s+(?:VIRTUAL\s+)?TABLE\s+IF\s+NOT\s+EXISTS\s+([a-zA-Z0-9_]+)",
        schema_sql,
        flags=re.IGNORECASE,
    )

    wl_dir = ROOT / "src/benchmark/workloads"
    if wl_dir.is_dir():
        workloads_rs = "\n".join(p.read_text(encoding="utf-8") for p in sorted(wl_dir.glob("*.rs")))
    else:
        workloads_rs = (ROOT / "src/benchmark/workloads.rs").read_text(encoding="utf-8")
    workloads = sorted(
        set(re.findall(r'id:\s*"(W\d+)"', workloads_rs)),
        key=lambda x: int(x[1:]),
    )

    micro_rs = (ROOT / "src/benchmark/micro.rs").read_text(encoding="utf-8")
    micro = sorted(
        set(re.findall(r'id:\s*"(M\d+)"', micro_rs)),
        key=lambda x: int(x[1:]),
    )

    dq_rs = (ROOT / "src/benchmark/dq.rs").read_text(encoding="utf-8")
    dq = sorted(
        set(re.findall(r'id:\s*"(DQ\d+)"', dq_rs)),
        key=lambda x: int(x[2:]),
    )

    comp_path = ROOT / "src/benchmark/competitors.rs"
    comp_tracks_path = ROOT / "src/benchmark/competitor_tracks.rs"
    competitors: list[str] = []
    if comp_path.exists():
        comp_rs = comp_path.read_text(encoding="utf-8")
        if comp_tracks_path.exists():
            comp_rs += "\n" + comp_tracks_path.read_text(encoding="utf-8")
        competitors = sorted(
            set(re.findall(r'id:\s*"(COMP-C\d+)"', comp_rs)),
            key=lambda x: int(x.split("C")[-1]),
        )

    prov_rs = (ROOT / "src/benchmark/provenance.rs").read_text(encoding="utf-8")
    pr_rules = sorted(
        set(re.findall(r'"(PR-\d+)"', prov_rs)),
        key=lambda x: int(x.split("-")[1]),
    )

    bench_mod = (ROOT / "src/benchmark/mod.rs").read_text(encoding="utf-8")
    spec_match = re.search(r'BENCHMARK_SPEC_VERSION\s*:\s*&str\s*=\s*"([^"]+)"', bench_mod)
    bench_spec_version = spec_match.group(1) if spec_match else "unknown"

    cargo_toml = (ROOT / "Cargo.toml").read_text(encoding="utf-8")
    ver_match = re.search(r'^version\s*=\s*"([^"]+)"', cargo_toml, flags=re.MULTILINE)
    app_version = ver_match.group(1) if ver_match else "unknown"

    cli_args_path = ROOT / "src/cli_args.rs"
    cli_src_text = (
        cli_args_path.read_text(encoding="utf-8")
        if cli_args_path.exists()
        else (ROOT / "src/main.rs").read_text(encoding="utf-8")
    )
    cmd_block = cli_src_text.split("enum Commands {")[1].split("\n}")[0]
    cli_commands = re.findall(r"^\s{4}([A-Z][A-Za-z0-9_]*)\s*(?:\{|,)", cmd_block, flags=re.MULTILINE)

    feature_catalog_path = ROOT / "src/feedback/feature_scorecard.rs"
    feature_catalog_count = 0
    if feature_catalog_path.exists():
        fc_txt = feature_catalog_path.read_text(encoding="utf-8")
        m_cat = re.search(
            r"pub\s+const\s+FEATURE_CATALOG\s*:\s*&\[FeatureKpiContract\]\s*=\s*&\[(.*?)\];",
            fc_txt,
            flags=re.DOTALL,
        )
        cat_txt = m_cat.group(1) if m_cat else fc_txt
        feature_catalog_count = len(re.findall(r"\bFeatureKpiContract\s*\{", cat_txt))

    dev_body_state_actions: list[str] = []
    if mcp_schemas_path.exists():
        raw_schemas = mcp_schemas_path.read_text(encoding="utf-8")
        m_dev = re.search(
            r"pub\s+const\s+DEV_BODY_STATE_ACTIONS\s*:\s*&\[&str\]\s*=\s*&\[(.*?)\];",
            raw_schemas,
            flags=re.DOTALL,
        )
        if m_dev:
            block_no_comments = re.sub(r"//.*", "", m_dev.group(1))
            dev_body_state_actions = re.findall(r'"([a-zA-Z0-9_]+)"', block_no_comments)

    memory_subcommands: list[str] = []
    data_cli_path = ROOT / "src/cli_subcommands/data.rs"
    if data_cli_path.exists():
        d_txt = data_cli_path.read_text(encoding="utf-8")
        if "pub(crate) enum MemoryCommands {" in d_txt:
            m_blk = d_txt.split("pub(crate) enum MemoryCommands {")[1].split("\n}")[0]
            memory_subcommands = [
                v.lower() for v in re.findall(r"^\s{4}([A-Z][A-Za-z0-9_]*)\s*(?:\{|\(|,)", m_blk, flags=re.MULTILINE)
            ]

    kernel_crates = sorted(
        p.name for p in (ROOT / "kernel").iterdir() if p.is_dir() and (p / "Cargo.toml").exists()
    ) if (ROOT / "kernel").is_dir() else []
    contrib_exts = sorted(
        p.name for p in (ROOT / "contrib").iterdir() if p.is_dir() and (p / "Cargo.toml").exists()
    ) if (ROOT / "contrib").is_dir() else []
    distributions = sorted(
        p.name for p in (ROOT / "distributions").iterdir() if p.is_dir() and (p / "Cargo.toml").exists()
    ) if (ROOT / "distributions").is_dir() else []

    design_specs = sorted(
        (ROOT / "docs/design_doc").glob("[0-9][0-9]-*.md"),
        key=lambda sp: int(re.match(r"^(\d+)-", sp.name).group(1)),
    ) if (ROOT / "docs/design_doc").is_dir() else []
    latest_design_spec = design_specs[-1].name if design_specs else ""

    # v1.7.2: 测试基线动态统计（静态 #[test] / #[tokio::test]），口径 = src + tests + kernel + contrib。
    # 不再读取 EVOLUTION_GUIDE.md 的手写锚点，避免“数字文档互抄”式漂移；锚点由 check_drift 反向校验。
    verified_test_count = 0
    test_re = re.compile(r"^\s*#\[(?:tokio::)?test\b", re.M)
    for _d in ("src", "tests", "kernel", "contrib"):
        for _f in (ROOT / _d).rglob("*.rs"):
            if "target" in _f.parts:
                continue
            verified_test_count += len(test_re.findall(_f.read_text(encoding="utf-8", errors="ignore")))

    return {
        "app_version": app_version,
        "counts": {
            "modules": len(modules),
            "mcp_tools": len(mcp_tools),
            "body_state_actions": len(body_state_actions),
            "dev_body_state_actions": len(dev_body_state_actions),
            "feature_catalog": feature_catalog_count,
            "memory_subcommands": len(memory_subcommands),
            "cli_commands": len(cli_commands),
            "spi_methods": len(spi_methods),
            "tables": len(tables),
            "workloads": len(workloads),
            "micro": len(micro),
            "dq": len(dq),
            "competitors": len(competitors),
            "pr_rules": len(pr_rules),
            "kernel_crates": len(kernel_crates),
            "contrib_exts": len(contrib_exts),
            "distributions": len(distributions),
            "verified_tests": verified_test_count,
        },
        "bench_spec_version": bench_spec_version,
        "latest_design_spec": latest_design_spec,
        "modules": modules,
        "mcp_tools": mcp_tools,
        "memory_subcommands": memory_subcommands,
        "cli_commands": cli_commands,
        "spi_methods": spi_methods,
        "tables": tables,
        "workloads": workloads,
        "micro": micro,
        "dq": dq,
        "competitors": competitors,
        "pr_rules": pr_rules,
        "kernel_crates": kernel_crates,
        "contrib_exts": contrib_exts,
        "distributions": distributions,
    }


def check_drift(manifest: dict, include_decks: bool = False) -> list[str]:
    errors: list[str] = []
    counts = manifest["counts"]

    guide_path = ROOT / "EVOLUTION_GUIDE.md"
    if not guide_path.exists():
        errors.append("缺少根目录 EVOLUTION_GUIDE.md")
    else:
        guide_text = guide_path.read_text(encoding="utf-8")
        tag_match = re.search(r"<!--\s*MANIFEST:([^>]+)-->", guide_text)
        if not tag_match:
            errors.append("EVOLUTION_GUIDE.md 缺少 <!-- MANIFEST: ... --> 机器校验锚点")
        else:
            pairs = dict(re.findall(r"([a-z_]+)=([0-9]+)", tag_match.group(1)))
            for key in (
                "modules",
                "mcp_tools",
                "spi_methods",
                "tables",
                "workloads",
                "micro",
                "dq",
                "pr_rules",
                "kernel_crates",
                "contrib_exts",
                "distributions",
            ):
                expected = counts[key]
                actual = int(pairs.get(key, -1))
                if actual != expected:
                    errors.append(
                        f"EVOLUTION_GUIDE.md 漂移: {key} 声明为 {actual}，源码实测为 {expected}"
                    )

    # 校验核心活跃文档不再残留过时计数（MCP 工具数 / SPI 方法数 / 模块数 / CLI 命令数）
    mcp_cnt = counts["mcp_tools"]
    spi_cnt = counts["spi_methods"]
    mod_cnt = counts["modules"]
    cli_cnt = counts["cli_commands"]
    active_docs = list(
        dict.fromkeys(
            [
                ROOT / "README.md",
                ROOT / "EVOLUTION_GUIDE.md",
                ROOT / "docs/arch/01-for-architects.md",
                ROOT / "docs/arch/02-for-developers.md",
                ROOT / "docs/arch/03-for-users.md",
                ROOT / "docs/src_doc/development.md",
                ROOT / "docs/manual/README.md",
                ROOT / "docs/manual/01-getting-started.md",
                ROOT / "docs/manual/03-cli-reference.md",
                ROOT / "docs/manual/04-mcp-integration.md",
                ROOT / "docs/manual/05-daemon-and-watcher.md",
                ROOT / "docs/manual/06-advanced-features.md",
                ROOT / "docs/manual/08-web-dashboard.md",
                ROOT / "docs/manual/09-hooks-integration.md",
                ROOT / "docs/manual/10-benchmark-and-roi.md",
                ROOT / "docs/design_doc/05-architecture.md",
                ROOT / "docs/design_doc/06-api-spec.md",
                ROOT / "docs/design_doc/07-data-model.md",
                ROOT / "docs/design_doc/16-dual-domain-audit-and-self-evolution-spec.md",
                ROOT / "docs/design_doc/20-plugin-microkernel-architecture-spec.md",
                ROOT / "docs/design_doc/24-brain-body-bus-and-connectors-spec.md",
                ROOT / "skills/agent-body-guide/references/full-reference.md",
                ROOT / "INSTALL.md",
                ROOT / "docs/markdown/why-agent-needs-agent-body.md",
            ]
            + sorted((ROOT / "skills").glob("*/SKILL.md"))
            + sorted((ROOT / "scripts").glob("build_*.py"))
            + (
                [p for p in sorted((ROOT / "presentation").glob("*.html")) if not p.name.startswith("why-")]
                if include_decks
                else []
            )
        )
    )
    obsolete_mcp_counts = [str(n) for n in range(39, mcp_cnt)]
    obsolete_mcp_pat = "|".join(obsolete_mcp_counts) if obsolete_mcp_counts else "39|40|41|42"
    obsolete_spi_counts = [
        str(count) for count in (55, 61, 65, 74, 78, 81, 82, 87) if count != spi_cnt
    ]
    obsolete_cli_counts = [str(n) for n in range(27, cli_cnt)]
    obsolete_cli_pat = "|".join(obsolete_cli_counts) if obsolete_cli_counts else "27|28|29"
    total_sla = counts["workloads"] + counts["micro"] + counts["dq"]
    stale_checks = [
        (
            re.compile(
                r"(?<!第\s)(?<!第)\b("
                + obsolete_mcp_pat
                + r")\s*(?:个)?\s*(?:原生)?\s*(?:MCP\s*)?(?:工具|Tools?)"
            ),
            f"MCP 工具数 (源码实测 {mcp_cnt})",
        ),
        (
            re.compile(r"\b(" + obsolete_mcp_pat + r")\s*MCP\b"),
            f"MCP 工具数 (源码实测 {mcp_cnt})",
        ),
        (
            re.compile(r"\b(" + obsolete_mcp_pat + r")/\1\b(?!\s*(?:对抗|拦截|ASR|通过))"),
            f"MCP Parity 计数 (源码实测 {mcp_cnt}/{mcp_cnt})",
        ),
        (
            re.compile(r"dev\s*\(18\)|ops\s*\(20\)|full\s*\(43\)|`dev`\s*18\s*/\s*`ops`\s*20\s*/\s*`full`\s*43"),
            f"MCP 档位工具数 (源码实测 dev 21 / ops 23 / full {mcp_cnt})",
        ),
        (
            re.compile(
                r"\b(" + "|".join(obsolete_spi_counts) + r")\s*(?:个)?\s*(?:核心)?(?:语义)?(?:统一)?\s*(?:SPI|方法|接口)"
            ),
            f"SPI 方法数 (源码实测 {spi_cnt})",
        ),
        (
            re.compile(r"\b(23|24|25|26)\s*(?:个|大)?\s*(?:Rust\s*)?(?:顶层)?(?:核心)?(?:子)?模块"),
            f"顶层模块数 (源码实测 {mod_cnt})",
        ),
        (
            re.compile(
                r"\b("
                + obsolete_cli_pat
                + r")\s*(?:个|组|大)?\s*(?:(?:CLI\s*)(?:顶层|顶级)?|(?:顶层|顶级)\s*(?:CLI\s*)?)(?:子)?(?:命令|Commands?)"
            ),
            f"CLI 顶级命令数 (源码实测 {cli_cnt})",
        ),
    ]
    for doc in active_docs:
        if not doc.exists():
            continue
        text = doc.read_text(encoding="utf-8")
        for pat, desc in stale_checks:
            for m in pat.finditer(text):
                # 允许历史变更或早期基线描述
                ctx = text[max(0, m.start() - 24) : min(len(text), m.end() + 24)]
                if any(tok in ctx for tok in ("→", "Phase ", "早期", "历史", "v0.3", "v1.1.0", "v1.4", "v2.0", "第 ", "43 历史", "对抗", "ASR", "拦截")):
                    continue
                if desc.startswith("MCP Parity"):
                    wide_ctx = text[max(0, m.start() - 40) : min(len(text), m.end() + 200)]
                    if (m.group(1) == str(total_sla) and ("全维门禁" in wide_ctx or "SLA" in wide_ctx)) or any(
                        tok in wide_ctx for tok in ("对抗", "ASR", "拦截")
                    ):
                        continue
                errors.append(
                    f"{doc.relative_to(ROOT)} 存在过期{desc}: '{m.group(0)}'"
                )

    for doc_rel in (
        "README.md",
        "docs/arch/01-for-architects.md",
        "docs/arch/03-for-users.md",
        "skills/agent-body-guide/SKILL.md",
    ):
        p = ROOT / doc_rel
        if p.exists() and "Agent 本体" not in p.read_text(encoding="utf-8"):
            errors.append(f"{doc_rel} 缺少 Tier-1 定位表达「Agent 本体」")

    # 校验 docs/README.md 与 EVOLUTION_GUIDE.md 均指向唯一活跃路线图
    active_roadmap = ROOT / "docs/src_doc" / ACTIVE_ROADMAP
    if not active_roadmap.exists():
        errors.append(f"唯一活跃路线图缺失: docs/src_doc/{ACTIVE_ROADMAP}")
    elif guide_path.exists():
        guide_text = guide_path.read_text(encoding="utf-8")
        if ACTIVE_ROADMAP not in guide_text:
            errors.append(
                f"EVOLUTION_GUIDE.md 活跃路线图漂移: 唯一活跃路线图为 {ACTIVE_ROADMAP}，但未在 Tier-0 入口登记"
            )
        docs_readme = ROOT / "docs/README.md"
        if docs_readme.exists() and ACTIVE_ROADMAP not in docs_readme.read_text(encoding="utf-8"):
            errors.append(
                f"docs/README.md 活跃路线图漂移: 唯一活跃路线图为 {ACTIVE_ROADMAP}，但未更新指向"
            )

    # 校验核心活跃文档、演说与生成脚本同步最新 Benchmark 版本、W1~W{wl_cnt}/DQ1~DQ{dq_cnt} 计数与规格书登记
    bench_ver = manifest["bench_spec_version"]
    dq_cnt = counts["dq"]
    bench_docs = active_docs + [
        ROOT / "INSTALL.md",
        ROOT / "docs/design_doc/10-benchmark-spec.md",
    ]
    bench_stale = [
        (re.compile(r"Benchmark\s*v3\.8|Bench\s*v3\.8"), f"过时 Benchmark 版本 (当前 v{bench_ver})"),
        (re.compile(r"\bW1~W18\b"), f"过时负载范围 (当前 W1~W{counts['workloads']})"),
        (re.compile(r"\bDQ1~DQ9\b"), f"过时 DQ 范围 (当前 DQ1~DQ{dq_cnt})"),
    ]
    for bdoc in bench_docs:
        if not bdoc.exists():
            continue
        btxt = bdoc.read_text(encoding="utf-8")
        for pat, desc in bench_stale:
            for m in pat.finditer(btxt):
                ctx = btxt[max(0, m.start() - 40) : min(len(btxt), m.end() + 40)]
                if any(tok in ctx for tok in ("→", "Phase 5", "历史", "演进", "早期", "v3.8`")):
                    continue
                errors.append(f"{bdoc.relative_to(ROOT)} 存在{desc}: '{m.group(0)}'")

    readme_file = ROOT / "README.md"
    if readme_file.exists():
        rtxt = readme_file.read_text(encoding="utf-8")
        if "19-knowledge-network-and-graph-recall-spec.md" not in rtxt:
            errors.append("README.md 缺少最新规格书 19-knowledge-network-and-graph-recall-spec.md 登记")
        if "20-plugin-microkernel-architecture-spec.md" not in rtxt:
            errors.append("README.md 缺少最新规格书 20-plugin-microkernel-architecture-spec.md 登记")
        latest_spec = manifest.get("latest_design_spec", "")
        if latest_spec:
            for spec_target in (
                ROOT / "README.md",
                ROOT / "docs/README.md",
                ROOT / "skills/agent-body-developer/SKILL.md",
            ):
                if spec_target.exists() and latest_spec not in spec_target.read_text(encoding="utf-8"):
                    errors.append(
                        f"[Check G] {spec_target.relative_to(ROOT)} 缺少最新设计规格书 {latest_spec} 登记"
                    )

    # 校验 CLI --help (src/cli_args.rs / src/main.rs) 中不再残留过时的 Benchmark 计数
    cli_help_text = (
        (ROOT / "src/cli_args.rs").read_text(encoding="utf-8")
        if (ROOT / "src/cli_args.rs").exists()
        else (ROOT / "src/main.rs").read_text(encoding="utf-8")
    )
    wl_cnt = counts["workloads"]
    pr_cnt = counts["pr_rules"]
    for m in re.finditer(r"W1~W(\d+)", cli_help_text):
        if int(m.group(1)) != wl_cnt:
            errors.append(
                f"CLI help 漂移: 发现 '{m.group(0)}'，源码实测为 W1~W{wl_cnt}"
            )
    for m in re.finditer(r"PR-01~(\d+)", cli_help_text):
        if int(m.group(1)) != pr_cnt:
            errors.append(
                f"CLI help 漂移: 发现 '{m.group(0)}'，源码实测为 PR-01~{pr_cnt}"
            )

    # 校验活跃部署与示例配置严禁残留旧路径前缀
    legacy_dir = "/." + "st" + "ew" + "ard"
    for deploy_rel in ("Dockerfile", "docker-compose.yml", "config.example.toml"):
        dp = ROOT / deploy_rel
        if dp.exists() and legacy_dir in dp.read_text(encoding="utf-8"):
            errors.append(f"{deploy_rel} 仍残留旧数据目录路径 '{legacy_dir}'，请统一改为 '/.agent-body'")

    # 校验根目录核心文件是否在 README.md「项目结构」中逐一登记并附描述（规约 #20 / ISSUE #34）
    readme_path = ROOT / "README.md"
    if readme_path.exists():
        readme_text = readme_path.read_text(encoding="utf-8")
        struct_match = re.search(r"## 项目结构\s*\n(.*?)(?=\n## |\Z)", readme_text, flags=re.S)
        if not struct_match:
            errors.append("README.md 缺少「## 项目结构」章节")
        else:
            struct_sec = struct_match.group(1)
            described_files = set(
                re.findall(r"^\s*-\s+`([^`/]+)`\s*:\s*\S+", struct_sec, flags=re.MULTILINE)
            )
            root_files = sorted(
                p.name
                for p in ROOT.iterdir()
                if p.is_file() and (not p.name.startswith(".") or p.name in (".gitignore", ".dockerignore"))
            )
            for rf in root_files:
                if rf not in described_files:
                    errors.append(
                        f"README.md 项目结构缺少根目录核心文件 `{rf}` 的逐项职责描述（规约 #20）"
                    )

    # 校验全仓活跃 Markdown 相对链接不断链（排除归档与早期 Phase 日志）
    md_candidates = sorted(
        set(list(ROOT.glob("*.md")) + list((ROOT / "docs").rglob("*.md")) + list((ROOT / "skills").rglob("*.md")))
    )
    for md in md_candidates:
        rel_s = md.relative_to(ROOT).as_posix()
        if (
            "docs/src_doc/archive" in rel_s
            or "docs/src_doc/progress-phase" in rel_s
            or "docs/design_doc/review" in rel_s
            or re.match(r"^docs/retrospective/\d{4}-\d{2}-\d{2}-", rel_s)
            or re.search(r"roadmap-phase([0-9]|[1-4][0-9]|5[01])\b", rel_s)
        ):
            continue
        md_text = md.read_text(encoding="utf-8", errors="ignore")
        md_no_code = re.sub(r"```.*?```", "", md_text, flags=re.S)
        for m in re.finditer(r"\[[^\]]+\]\(([^)]+)\)", md_no_code):
            target = m.group(1).strip()
            if not target or target.startswith(("http://", "https://", "mailto:", "#", "conversation://", "file://")):
                continue
            path_part = target.split("#", 1)[0].split("?", 1)[0].strip()
            if not path_part:
                continue
            resolved = Path(path_part) if path_part.startswith("/") else (md.parent / path_part).resolve()
            if not resolved.exists():
                errors.append(f"{rel_s} 存在断链: ({target})")

    # Check A: Cargo.toml app_version 跨端对齐校验 (Web UI / INSTALL / docs/README / 演说 HTML)
    app_ver = manifest["app_version"]
    idx_html = ROOT / "src/web/assets/index.html"
    if idx_html.exists() and f"v{app_ver}" not in idx_html.read_text(encoding="utf-8"):
        errors.append(f"src/web/assets/index.html 缺少当前版本号 v{app_ver}")
    install_md = ROOT / "INSTALL.md"
    if install_md.exists():
        itxt = install_md.read_text(encoding="utf-8")
        if f"v{app_ver}" not in itxt:
            errors.append(f"INSTALL.md 缺少当前版本号 v{app_ver}")
        if "软件包版本" in itxt and "v0.4.0" in itxt:
            errors.append(f"INSTALL.md 示例输出仍残留旧版本 v0.4.0 (当前 v{app_ver})")
    docs_readme_p = ROOT / "docs/README.md"
    if docs_readme_p.exists() and f"v{app_ver}.md" not in docs_readme_p.read_text(encoding="utf-8"):
        errors.append(f"docs/README.md 缺少最新 Release 说明链接 v{app_ver}.md")
    is_prerelease = "-" in app_ver
    if include_decks:
        for html_p in sorted((ROOT / "presentation").glob("*.html")):
            if html_p.name.startswith("why-"):
                continue
            htxt = html_p.read_text(encoding="utf-8")
            if not is_prerelease and f"v{app_ver}" not in htxt:
                errors.append(f"{html_p.relative_to(ROOT)} 缺少当前版本号 v{app_ver}")
            if "v1.0.0" in htxt:
                errors.append(f"{html_p.relative_to(ROOT)} 仍残留过时版本 v1.0.0 (当前 v{app_ver})")

    # Check B: 核心活跃文档与 SKILL 中的反引号源码/脚本路径存在性校验
    code_ref_re = re.compile(
        r"`((?:src|kernel|contrib|distributions|scripts|skills|presentation|tests)/[A-Za-z0-9_./-]+\.(?:rs|py|md|html|svg|sql|toml|js))`"
    )
    code_ref_docs = (
        [ROOT / "README.md", ROOT / "EVOLUTION_GUIDE.md", ROOT / "INSTALL.md", ROOT / "docs/README.md"]
        + sorted((ROOT / "docs/arch").glob("*.md"))
        + sorted((ROOT / "docs/manual").glob("*.md"))
        + sorted((ROOT / "skills").rglob("*.md"))
    )
    for cd in code_ref_docs:
        if not cd.exists():
            continue
        ctxt = cd.read_text(encoding="utf-8")
        for m in code_ref_re.finditer(ctxt):
            ref = m.group(1)
            if any(ch in ref for ch in ("*", "{", "<")) or ".." in ref:
                continue
            if not (ROOT / ref).exists():
                ln = ctxt[: m.start()].count("\n") + 1
                errors.append(f"{cd.relative_to(ROOT)}:{ln} 引用了不存在的路径 `{ref}`")

    # Check C: parity_api 47 工具与 src/web/server.rs 精确路由双向对齐校验
    parity_ops = ROOT / "src/web/parity_api/ops_endpoints.rs"
    server_rs = ROOT / "src/web/server.rs"
    if parity_ops.exists() and server_rs.exists():
        ptxt = parity_ops.read_text(encoding="utf-8")
        stxt = server_rs.read_text(encoding="utf-8")
        parity_entries = re.findall(r'"(body_[a-z0-9_]+)"\s*=>\s*\("([^"]+)",\s*"([^"]+)",', ptxt)
        if len(parity_entries) != mcp_cnt:
            errors.append(
                f"parity_api 映射数 ({len(parity_entries)}) 与 MCP 工具数 ({mcp_cnt}) 不一致"
            )
        for tool_name, cli_cmd, web_ep in parity_entries:
            if not cli_cmd.startswith("agent-body "):
                errors.append(f"parity_api 工具 `{tool_name}` CLI 前缀异常: `{cli_cmd}`")
            if "*" in web_ep:
                errors.append(f"parity_api 工具 `{tool_name}` 禁止通配路由 `{web_ep}`")
            m_ep = re.search(r"(/api/v1/[a-zA-Z0-9_/-]+)", web_ep)
            if not m_ep:
                errors.append(f"parity_api 工具 `{tool_name}` 缺少 /api/v1/ 路由: `{web_ep}`")
            elif f'"{m_ep.group(1)}"' not in stxt:
                errors.append(
                    f"parity_api 工具 `{tool_name}` 路由 `{m_ep.group(1)}` 未在 src/web/server.rs 注册"
                )

    # Check D/E/F: 一等公民交叉防漂移（contrib 数量 / CLI 与 SPI / 六重门禁 / 默认端口 8765 / SVG XML 合法性）
    contrib_cnt = counts["contrib_exts"]
    cli_cnt = len(manifest["cli_commands"])
    spi_cnt = counts["spi_methods"]
    stale_contrib_re = re.compile(
        r"(?:contrib\s*(?:9|10|11|九|十|十一)\s*(?:个)?(?:扩展|插件)?|(?:9|10|11|九|十|十一)\s*(?:个|套)?\s*(?:`?contrib`?|周边|标准五件套|磁吸)\s*(?:扩展|模块|插件)?)",
        re.IGNORECASE,
    )
    stale_cli_re = re.compile(
        r"\b(" + obsolete_cli_pat + r")\s*(?:组|个|大)?\s*(?:顶层\s*)?CLI(?:\s*(?:命令|Commands))?\b"
    )
    stale_spi_re = re.compile(r"(?:64\s*核心方法|8\s*窄能力\s*SPI)")
    stale_five_gate_re = re.compile(r"(?:五重|5\s*重)\s*(?:确定性)?(?:工程|质量)?门禁")
    stale_port_re = re.compile(r"(?:localhost|127\.0\.0\.1|:|--port\s+)8756\b")
    for doc in active_docs:
        if not doc.exists():
            continue
        rel_doc = doc.relative_to(ROOT).as_posix()
        txt_doc = doc.read_text(encoding="utf-8")
        if contrib_cnt >= 12:
            for m in stale_contrib_re.finditer(txt_doc):
                ctx = txt_doc[max(0, m.start() - 32) : min(len(txt_doc), m.end() + 32)]
                if any(tok in ctx for tok in ("Phase 70", "历史", "→", "前 9", "早期", "第 10 个", "第 11 个")):
                    continue
                errors.append(f"[Check D] {rel_doc} 残留过时 contrib 扩展计数 '{m.group(0)}' (实测 {contrib_cnt})")
        if cli_cnt >= 33:
            for m in stale_cli_re.finditer(txt_doc):
                ctx = txt_doc[max(0, m.start() - 24) : min(len(txt_doc), m.end() + 24)]
                if any(tok in ctx for tok in ("历史", "早期", "Phase 4", "Phase 5", "→")):
                    continue
                errors.append(f"[Check D] {rel_doc} 残留过时 CLI 计数 '{m.group(0)}' (实测 {cli_cnt})")
        if spi_cnt >= 66:
            for m in stale_spi_re.finditer(txt_doc):
                ctx = txt_doc[max(0, m.start() - 24) : min(len(txt_doc), m.end() + 24)]
                if any(tok in ctx for tok in ("历史", "早期", "Phase 7", "→")):
                    continue
                errors.append(f"[Check D] {rel_doc} 残留过时 SPI 计数 '{m.group(0)}' (实测 {spi_cnt})")
        if not rel_doc.startswith("docs/design_doc/0"):
            for m in stale_five_gate_re.finditer(txt_doc):
                ctx = txt_doc[max(0, m.start() - 32) : min(len(txt_doc), m.end() + 32)]
                if any(tok in ctx for tok in ("Phase 4", "Phase 5", "历史", "演进")):
                    continue
                errors.append(f"[Check E] {rel_doc} 残留过时「{m.group(0)}」(当前为六重门禁)")
        for m in stale_port_re.finditer(txt_doc):
            ctx = txt_doc[max(0, m.start() - 32) : min(len(txt_doc), m.end() + 32)]
            if "192.168." in ctx or "mesh" in ctx.lower():
                continue
            errors.append(f"[Check F] {rel_doc} 残留旧默认端口 8756: '{m.group(0)}' (当前 8765)")

    if include_decks:
        import xml.etree.ElementTree as ET
        for deck in sorted((ROOT / "presentation").glob("*.html")):
            if deck.name.startswith("why-"):
                continue
            rel_deck = deck.relative_to(ROOT).as_posix()
            dtxt = deck.read_text(encoding="utf-8")
            for idx, sm in enumerate(re.finditer(r"<svg\b.*?</svg>", dtxt, re.S), 1):
                try:
                    ET.fromstring(sm.group(0))
                except ET.ParseError as exc:
                    errors.append(f"[Check SVG] {rel_deck} svg#{idx} XML 解析失败: {exc}")

    arch_svg = ROOT / "docs/markdown/svg/architecture.svg"
    if arch_svg.exists() and "8756" in arch_svg.read_text(encoding="utf-8"):
        errors.append("[Check F] docs/markdown/svg/architecture.svg 仍残留旧端口 8756")

    # Check H: FEATURE_CATALOG count parity across CLI help, manual ROI doc, and deck visuals
    fc_cnt = counts.get("feature_catalog", 0)
    if fc_cnt > 0:
        for fc_target in (
            ROOT / "src/cli_args.rs",
            ROOT / "docs/manual/10-benchmark-and-roi.md",
            ROOT / "scripts/deck_visuals.py",
        ):
            if not fc_target.exists():
                continue
            ftxt = fc_target.read_text(encoding="utf-8")
            rel_f = fc_target.relative_to(ROOT).as_posix()
            for m in re.finditer(r"(\d+)\s*项\s*(?:反纸上谈兵特征|FEATURE_CATALOG|登记特征|合约)", ftxt):
                val = int(m.group(1))
                if val != fc_cnt:
                    errors.append(
                        f"[Check H] {rel_f} FEATURE_CATALOG 计数漂移: '{m.group(0)}' (源码实测 {fc_cnt})"
                    )
            for m in re.finditer(r"FEATURE_CATALOG[^\n]{0,20}?(\d+)\s*项", ftxt):
                val = int(m.group(1))
                if val != fc_cnt:
                    errors.append(
                        f"[Check H] {rel_f} FEATURE_CATALOG 计数漂移: '{m.group(0)}' (源码实测 {fc_cnt})"
                    )

    # Check I: README.md MCP profile table tool/action counts match live manifest
    if readme_path.exists():
        rtxt = readme_path.read_text(encoding="utf-8")
        expected_profiles = {
            "core": (10, 7),
            "dev": (21, counts.get("dev_body_state_actions", 68)),
            "ops": (23, counts.get("body_state_actions", 89)),
            "full": (counts.get("mcp_tools", 47), counts.get("body_state_actions", 89)),
        }
        for prof, (exp_tools, exp_actions) in expected_profiles.items():
            row_pat = re.compile(
                rf"^\|\s*\*\*`{prof}`[^|]*\|\s*\*\*(\d+)\*\*\s*\|[^|]*\|\s*(?:\*\*)?`?(\d+)`?(?:\*\*)?\s*\|",
                flags=re.MULTILINE,
            )
            m = row_pat.search(rtxt)
            if m:
                got_tools, got_actions = int(m.group(1)), int(m.group(2))
                if got_tools != exp_tools or got_actions != exp_actions:
                    errors.append(
                        f"[Check I] README.md MCP 档位 '{prof}' 表格漂移: 工具={got_tools}/动作={got_actions}，实测工具={exp_tools}/动作={exp_actions}"
                    )

    # Check J: 03-cli-reference.md memory subcommands match MemoryCommands enum
    cli_ref = ROOT / "docs/manual/03-cli-reference.md"
    mem_subs = manifest.get("memory_subcommands", [])
    if cli_ref.exists() and mem_subs:
        ctxt = cli_ref.read_text(encoding="utf-8")
        m_sec = re.search(r"### 2\.5 `memory`[^\n]*\n([^\n]+)", ctxt)
        if m_sec:
            line = m_sec.group(1)
            doc_subs = re.findall(r"`([a-z_]+)`", line)
            if set(doc_subs) != set(mem_subs):
                missing = sorted(set(mem_subs) - set(doc_subs))
                extra = sorted(set(doc_subs) - set(mem_subs))
                errors.append(
                    f"[Check J] docs/manual/03-cli-reference.md memory 子命令漂移: missing={missing}, extra={extra}"
                )

    # Check K: WebUI top-level data-view count drift + stale contrib/suite phrases
    if idx_html.exists():
        view_ids = set(re.findall(r'data-view="([^"]+)"', idx_html.read_text(encoding="utf-8")))
        view_cnt = len(view_ids)
        for vdoc in (
            ROOT / "docs/manual/08-web-dashboard.md",
            ROOT / "docs/manual/README.md",
            ROOT / "README.md",
            ROOT / "EVOLUTION_GUIDE.md",
        ):
            if not vdoc.exists():
                continue
            vtxt = vdoc.read_text(encoding="utf-8")
            rel_v = vdoc.relative_to(ROOT).as_posix()
            for m in re.finditer(r"(\d+)\s*大顶层视图", vtxt):
                if int(m.group(1)) != view_cnt:
                    errors.append(
                        f"[Check K] {rel_v} WebUI 顶层视图计数漂移: '{m.group(0)}' (index.html 实测 {view_cnt})"
                    )
            if "14 大功能工作台" in vtxt or "14 大工作台" in vtxt or "10 视图/14 工作台" in vtxt:
                errors.append(f"[Check K] {rel_v} 残留过时 '14 大(功能)工作台' 描述")

    # Dynamic FEATURE_CATALOG count check across README/EVOLUTION_GUIDE/skills
    fc_count = 0
    for fc_path in sorted((ROOT / "src/feedback").glob("feature_scorecard*.rs")):
        fc_txt = fc_path.read_text(encoding="utf-8")
        fc_count += len(re.findall(r"\bFeatureContract\s*\{", fc_txt))
    if fc_count > 0:
        for rel_f in (
            "README.md",
            "EVOLUTION_GUIDE.md",
            "skills/agent-body-developer/SKILL.md",
            "skills/agent-body-evolution-radar/SKILL.md",
            "skills/agent-body-guide/references/full-reference.md",
        ):
            fp = ROOT / rel_f
            if not fp.exists():
                continue
            ftxt = fp.read_text(encoding="utf-8")
            for m in re.finditer(r"(?:FEATURE_CATALOG|特征记分卡|特性记分卡|核心特性|CC-9_feature_scorecard_coverage)[^\n。；]{0,40}?(\d+)\s*项", ftxt):
                if int(m.group(1)) != fc_count:
                    errors.append(
                        f"[Check K] {rel_f} 特性记分卡数量漂移: '{m.group(0)}' (代码实测 {fc_count} 项)"
                    )

    stale_phrase_checks = (
        ("README.md", ("2 套活跃扩展", "44 套集成套件")),
        ("EVOLUTION_GUIDE.md", ("2 套活跃扩展", "44 套集成套件")),
        ("docs/src_doc/development.md", ("12 contrib", "14 大工作台")),
        ("docs/markdown/why-agent-needs-agent-body.md", ("44 套集成套件",)),
    )
    for rel_p, phrases in stale_phrase_checks:
        p = ROOT / rel_p
        if not p.exists():
            continue
        ptxt = p.read_text(encoding="utf-8")
        for ph in phrases:
            if ph in ptxt:
                errors.append(f"[Check K] {rel_p} 残留过时统计文案: '{ph}'")

    # Check L: 03-cli-reference.md covers all body / body emp / body role subcommands
    if cli_ref.exists():
        ctxt = cli_ref.read_text(encoding="utf-8")
        for cmd_file, enum_name, prefix in (
            (ROOT / "src/cli_args.rs", "BodyCommands", "body "),
            (ROOT / "src/cli_emp_args.rs", "EmpCommands", "body emp "),
            (ROOT / "src/cli_role_args.rs", "RoleCommands", "body role "),
        ):
            if not cmd_file.exists():
                errors.append(
                    f"[Check L] 缺少 CLI 枚举源码文件: {cmd_file.relative_to(ROOT).as_posix()}"
                )
                continue
            csrc = cmd_file.read_text(encoding="utf-8")
            enum_m = re.search(rf"pub(?:\(crate\))?\s+enum\s+{enum_name}\s*\{{(.*?)\n\}}", csrc, re.S)
            if not enum_m:
                errors.append(
                    f"[Check L] 未在 {cmd_file.relative_to(ROOT).as_posix()} 中找到枚举 {enum_name}"
                )
                continue
            override = None
            for ln in enum_m.group(1).splitlines():
                nm = re.search(r'#\[command\([^)]*name\s*=\s*"([^"]+)"', ln)
                if nm:
                    override = nm.group(1)
                vm = re.match(r"^\s{4}([A-Z][A-Za-z0-9]+)\s*(?:\{|\(|,)", ln)
                if vm:
                    v = vm.group(1)
                    kebab = override or re.sub(r"(?<!^)(?=[A-Z])", "-", v).lower()
                    override = None
                    if f"{prefix}{kebab}" not in ctxt:
                        errors.append(
                            f"[Check L] docs/manual/03-cli-reference.md 缺少子命令 '{prefix}{kebab}'"
                        )


    # Check M (v1.7.2): src/web 生产路由表与 docs/manual/08-web-dashboard.md 双向对账
    web_doc = ROOT / "docs/manual/08-web-dashboard.md"
    if web_doc.exists():
        wtxt = web_doc.read_text(encoding="utf-8")
        routes: set[str] = set()
        for rs_file in (ROOT / "src/web").rglob("*.rs"):
            prod = rs_file.read_text(encoding="utf-8", errors="ignore").split("#[cfg(test)]")[0]
            routes.update(re.findall(r'Method::\w+,\s*"(/api/v1/[^"]+)"', prod))
        undocumented = sorted(p for p in routes if p not in wtxt)
        if undocumented:
            errors.append(
                f"[Check M] docs/manual/08-web-dashboard.md 缺少 {len(undocumented)} 条已注册 REST 路由: "
                + ", ".join(undocumented[:6]) + (" ..." if len(undocumented) > 6 else "")
            )

    # Check N (v1.7.2): EVOLUTION_GUIDE MANIFEST 锚点 verified_tests 与动态统计一致；
    # 活跃文档与 Rust 源码不得残留“43 个原生 MCP 工具”类硬编码。
    guide_p = ROOT / "EVOLUTION_GUIDE.md"
    if guide_p.exists():
        gm = re.search(r"verified_tests=(\d+)", guide_p.read_text(encoding="utf-8"))
        if gm and int(gm.group(1)) != manifest["counts"]["verified_tests"]:
            errors.append(
                f"[Check N] EVOLUTION_GUIDE.md MANIFEST verified_tests={gm.group(1)} 与动态统计 {manifest['counts']['verified_tests']} 不一致"
            )
    stale_43 = re.compile(r"(?<![0-9.])43 ?(个原生 ?MCP|个 ?MCP|MCP 工具|个原生工具|tools\b)")
    for scan_root in ("src", "README.md", "INSTALL.md", "docs/manual", "docs/arch", "skills"):
        sp = ROOT / scan_root
        targets = [sp] if sp.is_file() else (list(sp.rglob("*.rs")) + list(sp.rglob("*.md")) + list(sp.rglob("*.js")) if sp.exists() else [])
        for tp in targets:
            for ln, line in enumerate(tp.read_text(encoding="utf-8", errors="ignore").splitlines(), 1):
                if stale_43.search(line) and not any(k in line for k in ("历史", "v1.4", "早期", "基线为 43", "曾")):
                    errors.append(f"[Check N] {tp.relative_to(ROOT).as_posix()}:{ln} 残留过期 '43 个 MCP 工具' 硬编码")

    return errors


def main() -> int:
    parser = argparse.ArgumentParser(description="Agent Body 架构清单与防漂移检查")
    parser.add_argument("--json", action="store_true", help="输出完整 JSON 架构快照")
    parser.add_argument("--check", action="store_true", help="执行文档数字防漂移检查")
    parser.add_argument(
        "--include-decks",
        action="store_true",
        help="将 presentation/*.html 演示文档纳入漂移检查（默认解耦）",
    )
    args = parser.parse_args()

    manifest = extract_manifest()
    if args.json:
        print(json.dumps(manifest, ensure_ascii=False, indent=2))
        return 0

    c = manifest["counts"]
    print(
        f"📦 Agent Body v{manifest['app_version']} 架构快照: {c['modules']} 模块 | {c['mcp_tools']} MCP工具 | "
        f"{c['spi_methods']} SPI方法 | {c['tables']} SQLite表 | "
        f"微内核:{c['kernel_crates']} 周边:{c['contrib_exts']} 发行版:{c['distributions']} | "
        f"Bench v{manifest['bench_spec_version']} (W:{c['workloads']}, M:{c['micro']}, DQ:{c['dq']}, COMP:{c['competitors']}, PR:{c['pr_rules']})"
    )

    if args.check:
        errors = check_drift(manifest, include_decks=args.include_decks)
        if errors:
            print("❌ 检测到架构文档漂移:")
            for err in errors:
                print(f"  - {err}")
            return 1
        print("✅ 0 drift: EVOLUTION_GUIDE.md 与核心活跃文档与源码事实完全一致")
    return 0


if __name__ == "__main__":
    sys.exit(main())

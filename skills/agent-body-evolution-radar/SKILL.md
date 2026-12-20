---
name: agent-body-evolution-radar
description: Run recurring ecosystem intelligence and architectural evolution reviews for agent-body (or similar agent infrastructure projects) across latest open-source projects, commercial platforms, and academic papers, then synthesize findings into a roadmap-aligned engineering development guide. Use when the user asks to scan latest Agent/AI infrastructure trends, benchmark agent-body against new open-source or commercial products and papers, extract borrowable ideas, run GAP analysis, or produce an iterative development guide.
---
# Agent Body Evolution Radar

Conduct a structured, evidence-backed ecosystem scan across open-source projects, commercial platforms, and academic papers, and convert the findings into an actionable engineering evolution guide mapped to the project's active roadmap.

## When to Use

- Periodic (monthly or quarterly) architecture and roadmap evolution reviews for `agent-body`

- Before starting a new milestone or major phase to check whether recent industry or academic breakthroughs change technical choices

- When the user asks to find borrowable ideas, mechanisms, or papers for `agent-body` and turn them into a development guide

- When evaluating build-vs-borrow decisions for core subsystems (PDP, memory, execution invariants, MCP governance, plugins, multi-host control plane)

## Steps

### 1. Anchor Current Baseline and Scope

Inspect the target repository's current release version, built capabilities, and active roadmap before searching externally. This prevents wasting research budget on capabilities the project already ships.

- Identify the current version, architecture baseline, and active milestone sequence (for example, M0 to M4)

- List already-shipped primitives as explicit exclusions so research targets genuine gaps and upgrades

- Anchor the research window to the current date (default: trailing 12 to 24 months)

### 2. Run Three-Track Parallel Verification

Execute three non-overlapping research tracks (in parallel when subagents or parallel search are available) using a symmetric attribute schema so every item is directly comparable:

- **Track A (Open-Source Projects)**: Agent runtimes, database-backed memory and knowledge graphs, durable execution engines, policy engines (PDP), identity/auth, MCP gateways, and sandboxes. Record: Repo URL, latest version/activity, storage/runtime architecture, concrete borrowable mechanisms, roadmap mapping, and verified practitioner failure modes.

- **Track B (Commercial Platforms & Enterprise Products)**: Hyperscaler agent control planes, edge/database-native agent state platforms, enterprise identity/MCP gateways, and memory SaaS. Record: Official URL, capabilities, core mechanism, verified pricing/limits (mark undisclosed explicitly), borrowable ideas, and structural advantages vs. commercial traps (lock-in, latency, billing meters).

- **Track C (Academic Papers)**: High-impact papers (arXiv, NeurIPS, ICML, ICLR, ACL, ICSE, SOSP/OSDI, VLDB/SIGMOD) covering agent memory/forgetting/sleep-time consolidation, continual learning/test-time adaptation, formal security/PDP/IFC, and agent OS/benchmarks. Record: Title, authors, venue/year, verified URL, formal mechanism, verified quantitative metrics, engineering translation, and production gaps.

### 3. Distill Fragmented Sparks First

Before presenting full comparison tables, extract 10 to 20 non-redundant, immediately actionable sparks grouped by architectural cut-plane (such as Policy & Security, Execution & Concurrency, Memory & Token Budget, MCP & Plugin Ecosystem, Multi-Host Control Plane). Drop anything that merely repeats existing project features.

### 4. Perform Endgame Deduction, GAP Analysis, and Multi-Option Decisions

Synthesize the three tracks using first-principles engineering judgment:

- **Endgame & GAP Matrix**: Map current baseline vs. industry frontier vs. primary contradiction vs. target milestone.

- **Multi-Option Architectural Decisions**: For the top 2 to 4 high-impact design forks, compare 2 to 3 concrete options across latency/footprint, expressiveness/verification, and operational risk. State one clear recommendation and explicit **reversal triggers** (conditions under which the choice should flip).

### 5. Produce the Milestone-Mapped Engineering Guide and Redlines

Translate validated mechanisms into a developer-ready guide (saved as Markdown in the repo's dev docs or delivered in Canvas):

- Break down concrete engineering tasks per active milestone with exact module/trait/schema hooks

- Define **quantifiable acceptance criteria** for every milestone (latency SLA, attack success rate, replay consistency, A/B benchmark uplift)

- Close with an explicit **Anti-Pattern Redlines ("Deliberately Not Doing")** section grounded in verified practitioner failures from the scan

## Verification Checklist

Confirm every item before finalizing the deliverable:

- Every external project, commercial product, paper, version, price, and benchmark metric is backed by a verified primary URL

- Vendor-reported benchmarks are explicitly labeled as self-reported rather than independent truth

- Undisclosed commercial pricing or unverified figures are explicitly marked instead of guessed

- Every recommended mechanism maps to a concrete milestone and verifiable acceptance metric

- Zero already-built features are padded in as "new" recommendations

## Gotchas

- **Do not fall for hype without checking practitioner issues**: Always inspect recent GitHub issues, changelogs, and independent evaluations; real bugs (cost blowups, retry amplification, DNS/TLS edge cases, token overhead in small catalogs) are often more valuable than marketing features.

- **Do not hardcode one-off dates or versions in reusable templates**: Re-anchor baseline version and current date on every run so the skill stays evergreen across milestones.

- **Do not mix template labels into narrative prose**: Keep the guide crisp, direct, and grounded in concrete engineering trade-offs rather than generic filler.

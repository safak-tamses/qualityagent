<div align="center">

# QualityAgent

### The enterprise quality and security orchestration platform for AI coding agents

**No AI-generated change reaches your codebase without passing independent verification.**

[![CI](https://github.com/safak-tamses/qualityagent/actions/workflows/ci.yml/badge.svg)](https://github.com/safak-tamses/qualityagent/actions/workflows/ci.yml)
![Stage](https://img.shields.io/badge/stage-v0.1%20pre--release-blue)
![Core](https://img.shields.io/badge/core-Rust%202024-orange)
![IDE](https://img.shields.io/badge/IDE-VS%20Code%20%7C%20IntelliJ-6f42c1)
![Agents](https://img.shields.io/badge/agents-Claude%20%7C%20Copilot%20%7C%20Local%20LLM-555)
![License](https://img.shields.io/badge/license-proprietary-lightgrey)

[Türkçe](README.md) · **English**

[Platform](#the-platform) ·
[Architecture](#platform-architecture) ·
[Agent catalog](#agent-catalog) ·
[Working today](#working-today) ·
[Enterprise features](#enterprise-features) ·
[Roadmap](docs/roadmap.md) ·
[Documentation](#documentation)

</div>

---

## The problem

Engineering teams now hand a growing share of their code to AI coding agents: Claude Code,
GitHub Copilot and in-house LLMs. These agents write code far faster than people do, but
enterprise quality and security processes were never designed for that speed:

- When an agent says "done", that does not mean the code is correct, secure or compliant with
  company standards. The agent is approving its own work.
- Static analysis, security scanning and tests run only at PR or CI time. By then the context is
  gone and every fix costs more.
- Each team, agent and IDE has its own rules and tools. There is no single quality policy and no
  audit evidence across the organisation.

## The platform

**QualityAgent is an enterprise agent platform that works with any IDE or coding agent. It
verifies code changes in an isolated candidate workspace, runs quality and security checks
through specialist agents, has the same coding agent fix what it finds, and promotes only the
changes that pass an independent quality gate.**

QualityAgent does not build yet another SonarQube, Fortify, ESLint or test framework. It brings
these proven engines together in **one control plane**, has them verify AI-generated code
**while it is being written**, and sends the findings back to **the agent that wrote the code**.

```mermaid
flowchart LR
    Dev([Developer]) -- prompt --> CA["Coding agent<br/>Claude · Copilot · ACP · Local LLM"]
    CA -- "change" --> Cand["Isolated candidate<br/>workspace"]
    Cand --> Core{"QualityAgent<br/>Core"}
    Core -- "per policy" --> V["Validators<br/>static analysis · SAST · SCA · secrets ·<br/>build · tests · architecture · …"]
    V -- findings --> Core
    Core -- "FAIL: task + evidence" --> CA
    Core -- "PASS" --> Repo[("Approved code")]
    Core -- "BLOCK / UNKNOWN" --> Stop["Reverted<br/>evidence kept"]
    Core -. "audit, policy" .- CP["Enterprise<br/>Control Plane"]

    classDef core fill:#1f6feb,color:#fff,stroke:#1f6feb
    classDef ok fill:#2da44e,color:#fff,stroke:#2da44e
    classDef bad fill:#cf222e,color:#fff,stroke:#cf222e
    class Core core
    class Repo ok
    class Stop bad
```

The platform keeps three responsibilities strictly apart:

| Role | Who | Responsibility |
|---|---|---|
| **Coding agent** | Claude Code, GitHub Copilot, ACP agents, in-house agents, the QualityAgent Managed Runtime | Plans and changes code |
| **QualityAgent Core** | This repository | Sessions, events, changes, policy, agent execution, the repair loop and the final decision |
| **Quality agents and tool providers** | Sonar, Fortify, SCA, linters, test tools, plus AI-assisted specialists | Independent analysis, root cause, remediation plan |

A coding agent is never allowed to approve its own code. The final decision belongs to the
**Quality Gate**, which acts only on evidence from deterministic validators.

## Product principles

| Principle | What it means |
|---|---|
| **Deterministic verification, AI-assisted reasoning** | Decisions always rest on evidence from deterministic tools. AI interprets findings, explains root causes and writes repair tasks, but an agent saying "fixed" is never treated as verification. |
| **Platform independence** | The Core is not embedded in an IDE. Each coding agent connects through a thin adapter, and the enforcement level follows what each platform can really do. |
| **Safe defaults** | An unknown result is never a pass. Candidate changes stay isolated until approved. Agents run with least privilege. |
| **Legacy debt is separate from new changes** | The default bar is not "zero findings in the whole repository" but "this change introduced no new problems". Existing code does not block work. |
| **Auditability** | Every decision is recorded with its policy, tool and version, snapshot, finding and agent instruction. |

## Platform architecture

```mermaid
flowchart TB
    subgraph DX["Developer experience"]
        direction LR
        vsc["VS Code"] ~~~ ij["IntelliJ"] ~~~ cli["CLI"] ~~~ web["Web Console"]
    end
    subgraph AD["Integration adapters"]
        direction LR
        cc["Claude Code"] ~~~ cp["GitHub Copilot"] ~~~ acp["ACP agents"] ~~~ llm["Local / company LLM"] ~~~ cicd["Git hooks · CI/CD"]
    end
    subgraph CORE["QualityAgent Core"]
        direction TB
        c1["Session Manager · Change Tracker · Project Profiler"]
        c2["Policy Engine · Trigger Router · Orchestrator"]
        c3["Workspace Isolation · Agent Runtime · Tool Gateway"]
        c4["Finding Normalizer · Correlator · Remediation Coordinator"]
        c5["Independent Validator · Quality Gate · Promotion Controller"]
        c6["Audit · Secrets · Permissions · Budgets · Recovery"]
        c1 --> c2 --> c3 --> c4 --> c5
    end
    subgraph ECO["Agent and tool ecosystem"]
        direction LR
        det["Deterministic providers<br/>Sonar · Fortify · SCA · Secrets ·<br/>Linters · Build · Tests · DAST"]
        ai["AI specialist agents<br/>Architecture · Security reasoning · RCA ·<br/>Review · Test design · Remediation"]
        ent["Enterprise systems<br/>Git · CI/CD · Issue tracker ·<br/>Policy repository · SIEM"]
    end
    DX --> AD -- "normalized lifecycle events" --> CORE --> ECO
```

- The **control plane** owns decisions: sessions, policy, agent selection, budgets, finding
  correlation, the quality gate and audit.
- The **execution plane** does the work: analysis tools, build and test commands, AI agent tasks
  and file changes in the isolated workspace.

Detailed component, data-flow and deployment diagrams: [docs/architecture.md](docs/architecture.md)
*(detailed documentation is currently in Turkish)*.

## The quality loop

Whatever validators run, every AI change goes through the same loop:

```mermaid
flowchart LR
    A["Agent wants to<br/>finish its turn"] --> B["Change set<br/>+ snapshot hash"]
    B --> C["Policy: which<br/>validators?"]
    C --> D["Independent analysis<br/>(parallel providers)"]
    D --> E["Compare with baseline<br/>new findings only"]
    E --> F{"Quality Gate"}
    F -- PASS --> G["Promote"]
    F -- FAIL --> H["Repair task to<br/>the same agent"] --> A
    F -- "limit / UNKNOWN" --> I["BLOCK + revert"]
```

| Result | Meaning |
|---|---|
| **PASS** | Evidence is complete and there are no new blocking findings, so the change is promoted |
| **FAIL** | New findings exist, so they go back to the same agent session as a task, with evidence |
| **UNKNOWN** | Evidence is missing (tool down, analysis incomplete, file changed). Never treated as a pass |
| **WAIVED** | Policy allowed a justified exception, and it is written to the audit log |

Details: [docs/quality-loop.md](docs/quality-loop.md).

## Agent catalog

In the long run the platform covers **73 specialist agents** across nine domains. An agent runs
only when the project profile, policy, trigger and capabilities call for it.

| Domain | Example agents |
|---|---|
| **Governance, requirements & risk** | Project Profiler, Change Impact, Threat Modeling, Architecture Review, Compliance & Evidence, Data Privacy |
| **Code quality & architecture** | Static Code Quality *(Sonar, working in the MVP)*, Language Lint, Complexity & Duplication, Architecture Conformance, API Compatibility, Code Review |
| **Application security & DevSecOps** | SAST, SCA, Secret Detection, DAST, API Security, Container, IaC, Kubernetes, Cryptography, SBOM & License, Vulnerability Triage |
| **Test engineering** | Build & Compile, Unit Test, Integration, Contract, E2E/UI, Regression Selection, Coverage, Mutation, Flaky Test, Performance, Resilience |
| **Database & data** | Database Migration, SQL & Query Performance, Data Contract & Schema, Data Quality |
| **Build, release & supply chain** | Build Reproducibility, Artifact Integrity, Dependency Policy, Release Readiness, Deployment Safety |
| **Documentation & DX** | Documentation Consistency, API Documentation, ADR, Onboarding |
| **Operations & reliability** | Observability, SLO & Reliability, Logging & Audit, Runbook Readiness, Cost Efficiency |
| **Technology-specific** | Mobile, Frontend, Backend Service, AI/ML Model Quality, LLM Application Security |

Investment is prioritised in four tiers:

| Tier | Scope |
|---|---|
| **Tier 0 — Core Assurance** | Build, lint, Sonar, secret detection, unit tests, SCA, Quality Gate |
| **Tier 1 — Engineering Quality** | Architecture, API compatibility, integration tests, coverage, documentation |
| **Tier 2 — Security & Release** | Fortify/SAST, DAST, container/IaC, SBOM, release readiness |
| **Tier 3 — Enterprise & Runtime** | Compliance evidence, SLOs, operations, cloud posture, advanced performance |

Each agent is described by a versioned **manifest** (triggers, inputs, outputs, permissions,
limits). Organisations can write their own agents with the **Agent SDK** and distribute them
through a private registry. Full catalog:
[platform plan §6](qualityagent-ultimate-platform-plan.md#6-nihai-agent-kataloğu) *(Turkish)*.

## Enforcement modes

| Mode | Guarantee | When |
|---|---|---|
| **Strict** | No unverified change is **ever written** to the main workspace | The agent can run in an isolated workspace and supports stop interception and same-session feedback |
| **Assisted** | The change is written to the main workspace and **reverted** if it is blocked | The agent writes to the open workspace (for example Copilot) |
| **Advisory** | Findings are shown; nothing is blocked | Integrations whose lifecycle cannot be intercepted |

The mode is derived from what each integration **really** supports. No integration is sold with a
guarantee it cannot deliver. Details: [docs/integrations.md](docs/integrations.md).

## Deployment models

| Model | Description |
|---|---|
| **Local developer** | The Core runs on the developer's machine; code never leaves it |
| **Hybrid** | A local runner keeps code and sensitive data inside the company network; a central server manages policy, catalog, licensing and audit |
| **Enterprise managed** | Central policy, identity (SSO), RBAC, audit and reporting on a multi-tenant control plane |
| **CI/CD** | The same policy and gate contract in the pipeline; a pass in the IDE is never reused for a different commit |

---

## Working today

All ten phases of the platform plan (Phases 0–9) and the enterprise decision list (K1–K13) are
**complete**: 272 Rust tests, with fmt, clippy `-D warnings` and tests in CI on every commit. The
Core that began as the Sonar-first MVP now runs 17 built-in validators, the enterprise control
plane and an evidence chain from prompt to release. Next up: **the v0.1 release and real-world
verification** ([roadmap](docs/roadmap.md), visual version: `docs/roadmap.html`).

| | Platform target | Today |
|---|---|---|
| Validators | 73 agents, deterministic and AI | SonarQube for IDE, secrets, SAST, SCA + SBOM, dependency admission, agent guard, container/IaC, architecture, API compatibility, coverage, test requirement, migrations, performance, operations, threat model, hotspots; external `qualityagent-v1` / SARIF / MCP validators ✅. AI specialist agents planned |
| Coding agents | All major agent families, ACP, MCP | Claude Code (chat + CLI), Copilot (VS Code + CLI), Cursor ⚠, ACP agents (`qualityagent acp`), MCP (`qualityagent mcp`, `protocol: mcp` validators), OpenAI-compatible clients, Managed Runtime ✅ |
| Enforcement | Strict / Assisted / Advisory | All three ✅ |
| Policy | Platform → enterprise → team → repo → session | Layers and locks, enterprise policy (MDM / `policy pull`), control plane rollout, report-only rollout (`reportOnly`) ✅ |
| User interface | IDE + web console | VS Code panel ✅, IntelliJ ✅, CLI ✅, web console + SSO (OIDC) ✅ |
| Audit | Central, evidence export | Local SQLite, control plane (SQLite/PostgreSQL), evidence bundle mapped to SOC 2 / ISO 27001 / NIST SSDF, webhooks and SIEM feed, AI attribution in git notes ✅ |
| Deployment | Local / hybrid / enterprise / CI | Local ✅, CI/CD (GitHub, GitLab, Azure, Jenkins, Bitbucket) ✅, control plane ✅; signed release and marketplaces are [owner steps](docs/owner-actions.md) |

### Supported agents

| Agent | Surface | Mode | Feedback channel |
|---|---|---|---|
| Claude Code | Chat panel + CLI | **Strict** / Assisted | `Stop` hook → `decision: block` |
| GitHub Copilot | VS Code agent mode | Assisted | VS Code agent hooks |
| GitHub Copilot CLI | Terminal | Assisted | `agentStop` hook |
| Local / company LLM | Continue, Cline, Roo, Aider… | Assisted | The LLM Gateway holds the final answer and injects the repair task |
| QualityAgent Managed Runtime | VS Code, IntelliJ, CLI | **Strict** | Built-in agent loop |

### Quick start

**Requirements:** macOS or Linux, Rust 1.89+, git, Java 21, VS Code and
[SonarQube for IDE](https://marketplace.visualstudio.com/items?itemName=SonarSource.sonarlint-vscode).

```bash
git clone https://github.com/safak-tamses/qualityagent.git && cd qualityagent
./scripts/install.sh                                            # qualityagent, qa-hook, qa-spike
code --install-extension extensions/vscode-qualityagent/dist/qualityagent-0.1.0.vsix
qualityagent doctor
```

Open a git project in VS Code. In the **QualityAgent** panel in the activity bar, pick your agent
(**Copilot**, **Claude** or **Local LLM**) and switch the **Quality Gate** **ON**. From then on,
every piece of code that agent writes is analysed by Sonar, and the agent cannot finish until it
has fixed the findings.

Full setup and a first test: [docs/getting-started.md](docs/getting-started.md).

### Verified

Every integration assumption was tested with real tools: SonarQube for IDE (VS Code and IntelliJ,
local and connected mode), SonarQube MCP Server 1.34, Claude Code, GitHub Copilot, Continue and
Cline. These tests uncovered three fail-open gaps, all of which are closed. Evidence:
[docs/phase0-results.md](docs/phase0-results.md).

## Roadmap

```mermaid
flowchart LR
    F0["Phase 0<br/>Contracts and<br/>validation"]:::done --> F1["Phase 1<br/>Core<br/>foundation"]:::done --> F2["Phase 2<br/>Sonar-first<br/>MVP"]:::done --> F3["Phase 3<br/>Agent and IDE<br/>adapters"]:::done --> F4["Phase 4<br/>Quality<br/>agents"]:::done --> F5["Phase 5<br/>Security &<br/>enterprise"]:::done --> F6["Phase 6<br/>Test, architecture,<br/>operations"]:::done --> F7["Phase 7<br/>Enterprise<br/>control plane"]:::done --> F8["Phase 8<br/>Agent SDK and<br/>ecosystem"]:::done --> F9["Phase 9<br/>Lifecycle<br/>governance"]:::done
    F9 --> F10["Phase 10<br/>Enterprise scale<br/>K1–K13"]:::done --> F11["Phase 11<br/>v0.1 release and<br/>field verification"]:::active --> F12["Phase 12<br/>Catalog expansion<br/>AI specialists"]:::todo --> F13["Phase 13<br/>Enterprise<br/>operations"]:::todo

    classDef done fill:#2da44e,color:#fff,stroke:#2da44e
    classDef active fill:#bf8700,color:#fff,stroke:#bf8700
    classDef todo fill:#eaeef2,color:#24292f,stroke:#8c959f
```

| Phase | Goal | Status |
|---|---|---|
| 0–2 | Contracts, Core, Sonar-first MVP | ✅ Done |
| 3 | Coding agent and IDE adapters (Claude, Copilot, Cursor ⚠, ACP, MCP, VS Code, IntelliJ, Managed Runtime) | ✅ Done (Cursor and ACP pending real-environment verification) |
| 4 | Multiple validators: secret detection ✅, SAST ✅, parallel validators ✅, finding correlation ✅, policy profiles ✅, build/lint/tests ✅, changed-line coverage ✅, SCA + SBOM ✅, architecture rules ✅, API compatibility ✅ | ✅ Done |
| 5 | Security and enterprise: SAST ✅, Fortify/DAST (SARIF) ✅, container/IaC (Trivy) ✅, SBOM ✅, threat model gate ✅, waiver approver RBAC ✅, Vault ✅, compliance evidence ✅ | ✅ Done |
| 6 | Testing, architecture and operations: test requirement, regression selection, impact graph, performance, migrations, SLO/runbook | ✅ Done |
| 7 | Enterprise control plane: multi-tenant server (SQLite/PostgreSQL), web console, policy rollout, private agent registry, trend dashboard | ✅ Done |
| 8 | Extensible platform: Provider SDK v1, Agent SDK (Python/TypeScript), signed plugins, registry, conformance suite, permission sandbox | ✅ Done |
| 9 | From prompt to production: PR/merge gate and CI/CD adapters ([ci.md](docs/ci.md)), artifact provenance, release readiness, production telemetry feedback ([lifecycle.md](docs/lifecycle.md)) | ✅ Done |
| 10 | Enterprise scale: 13 decisions from the market comparison ([enterprise-gap-analysis.md](docs/enterprise-gap-analysis.md)) | ✅ Done |
| 11 | v0.1 release: signed packages, marketplaces, verification with Cursor, ACP, Copilot CLI, Windows and a real PR ([owner-actions.md](docs/owner-actions.md)) | 🟡 Current |
| 12 | Catalog expansion: AI specialist agents (code review, root cause, test design), mutation and flaky tests, accessibility, data privacy | ⏳ Planned |
| 13 | Enterprise operations: SCIM, high availability, licensing and usage metering, server-side analysis provider | ⏳ Planned |

Details, near-term priorities and product tiers: [docs/roadmap.md](docs/roadmap.md).
Visual roadmap: [docs/roadmap.html](docs/roadmap.html) (`python3 -m http.server 3001 --directory docs`).

## Enterprise features

We compared similar products (Sonar, Snyk, Codacy, Qodo, Semgrep, Checkmarx, GitHub, CodeRabbit,
Endor Labs, Veracode, Apiiro, Git AI) and implemented the resulting decision list:

| # | Feature | Command / setting |
|---|---|---|
| K1 | Dependency admission: allow/deny lists, typosquats, packages missing from the registry or too new, malicious packages (OSV `MAL-`) | `dependencies` |
| K2 | Agent guard: invisible Unicode, agent configuration files, unapproved MCP servers and model endpoints | `agent-guard` |
| K3 | Guidance before the prompt: the effective policy and the rules that block most often in this repo are added to the first prompt | `promptGuidance` |
| K4 | Gradual enforcement: a rule reports first, then blocks | `reportOnly` |
| K5 | AI attribution: which agent wrote which commit, with the gate decision, in git notes | `qualityagent notes` |
| K6 | Notifications (webhook, Slack, file; HMAC-signed) and an audit feed for SIEM | `notifications`, `/v1/audit?since=` |
| K7 | CWE and OWASP tags on findings; SOC 2, ISO 27001, NIST SSDF and EU AI Act mapping in the evidence bundle | `qualityagent evidence` |
| K8 | Support bundle without secrets or source code | `qualityagent doctor --bundle` |
| K9 | Token usage for gateway turns and a repair budget | `maxRepairTokens`, `qualityagent metrics` |
| K10 | SSO for the control plane (OIDC; Okta, Entra ID, Google) | `/v1/sso` |
| K11 | Policy suggestions from audit records | `qualityagent policy suggest` |
| K12 | Campaigns that have the agent fix legacy findings batch by batch | `qualityagent campaign` |
| K13 | Impact of a library change on consumer repositories (advisory) | `qualityagent impact --consumer` |

## Documentation

Detailed documentation is currently in Turkish; English versions will follow.

| Document | Contents |
|---|---|
| [Platform plan](qualityagent-ultimate-platform-plan.md) | Product vision and end-to-end system plan |
| [Roadmap](docs/roadmap.md) | Current phase, next steps, platform phases, product tiers |
| [Visual roadmap](docs/roadmap.html) | Where we are, what comes next and agent catalog coverage on one page |
| [Enterprise comparison](docs/enterprise-gap-analysis.md) | Market research, the K1–K13 decision list, sources |
| [Owner actions](docs/owner-actions.md) | Work that needs an account, a certificate or a decision |
| [Architecture](docs/architecture.md) | System context, components, crates, data flow, deployment |
| [Quality loop](docs/quality-loop.md) | Validation pipeline, gate decision, baseline, repair loop, state machine |
| [Integrations](docs/integrations.md) | Per-agent flows, isolation, enforcement modes |
| [CI/PR gate](docs/ci.md) | `qualityagent ci`, GitHub Action, SARIF, exit codes |
| [Security](docs/security.md) | Threat model, trust boundaries, fail-closed design |
| [Getting started](docs/getting-started.md) | Installation, VS Code panel, CLI, troubleshooting |
| [Configuration](docs/configuration.md) | Policy layers and every setting |
| [Operations](docs/operations.md) | Recovery, upgrades, retention, metrics |
| [Development](docs/development.md) | Building, testing, adding validators and agents |
| [Integration contracts](docs/integration-contracts.md) | `/v1` API, hook, gateway and provider contracts |
| [Control plane](docs/control-plane.md) | Multi-tenant server, web console, SSO, policy rollout, audit feed |
| [Lifecycle](docs/lifecycle.md) | Provenance, release readiness, production feedback, AI attribution, campaigns |
| [Plugins](docs/plugins.md) and [Agent SDK](docs/agent-sdk.md) | Signed validator plugins, registry, sandbox; Python/TypeScript SDK |
| [MVP technical design](qualityagent-sonar-first-mvp-tasarimi.md) | Sonar-first MVP design (v1.2) |
| [ADRs](docs/adr/) | Architecture decision records |
| [Phase 0 results](docs/phase0-results.md) | Evidence from validation with real tools |

## Repository layout

```text
core/crates/       Platform Core: domain, policy, session, workspace, findings, provider SPI,
                   gate, remediation, audit, ipc, orchestrator, agent runtime
core/apps/         qualityagent daemon + CLI, qualityagent-control-plane
adapters/          Coding agent adapters: hooks (Claude, Copilot, Cursor), LLM Gateway, CI templates
providers/         Validators: sonar-ide-bridge, secrets, sast, sca, dependencies, agent-guard, iac, …
extensions/        VS Code (TypeScript) and IntelliJ (Kotlin) extensions
schemas/           JSON Schema contracts generated from the Rust types
agents/manifests/  Agent manifests
docs/              Architecture, contracts, ADRs, roadmap
```

## License

Copyright © 2026 QualityAgent. All rights reserved. This is proprietary software; it may not be
copied, distributed or used in derivative works without written permission.

SonarQube, SonarQube for IDE and SonarQube MCP Server are products of SonarSource SA. QualityAgent
uses them through their official interfaces and is not affiliated with SonarSource. Other product
names are trademarks of their respective owners.

# MODEL_ROUTING — P2 (runtime: Mistral Vibe CLI, not Claude Code)

Runtime adaptation (per persistent-code SKILL "Runtime behavior"): no
Claude Code `Workflow` tool in this runtime; the pipeline runs through
this session's subagent system (`tools.agents`), which has no per-agent
model selection — agents inherit the session model. Routing map:

| Role | Agent | Model |
|---|---|---|
| main orchestrator + integrator | this session | inherited (1) |
| context scout (Phase 1) | `p2-mapper` (explore config, read-only) | inherited |
| spec/arch author | main session (from seed spec + map) | inherited |
| adversarial critic (Phase 2 + 4) | fresh `p2-critic` child per review pass | inherited |
| implementer (Phase 3) | dedicated child in an isolated git worktree | inherited |
| verifiers (Phase 4) | fresh children per dimension | inherited |

(1) The skill's 1M+ preflight script is Claude Code-specific and cannot
introspect this runtime's window from inside the session — NOT VERIFIED:
the session model's exact context size. Mitigation (proven on the S4
build): all context-heavy reading lives in subagents with fresh windows;
every artifact, decision, and gate lands on disk (.persistent-code/p2/,
docs/IMPLEMENTATION_HANDOFF.md); the ledger's resume pointer keeps the
loop resumable across compaction; delegation-heavy orchestration keeps
the main loop's working set small.

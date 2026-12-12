# Technical design and test-driven implementation plan for a large-scale multi-agent AI core

Build the core as a **durable workflow engine with agents as replaceable workers**. An agent can propose a plan, request a tool, produce evidence, or challenge another agent’s conclusion. The core owns the decisions that must survive a crash or withstand concurrent requests, including which tasks exist, who may execute them, how much they may spend, and what counts as completion.

I’ve treated **TDD** in both senses: a *technical design document* and a *test-driven development plan*. The reference design assumes Python, PostgreSQL, object storage, and tenant-isolated workloads. The running example is a research system that compares technical documents. The architecture also applies to other workflows with explicit inputs, bounded actions, and verifiable outputs. The capacity figures below are proposed engineering targets. They have not been benchmarked.

## 1. Articles worth reading, and what each changes in the design

| Article | What it contributes | Design consequence |
|---|---|---|
| [Why Do Multi-Agent LLM Systems Fail?](https://arxiv.org/abs/2503.13657) | The researchers analyzed 1,642 execution traces and identified 14 failure modes spanning system specification, coordination, and verification or termination. | Test unclear handoffs, duplicate work, missed requirements, and premature completion as explicitly as crashes. Start here if you are designing the core. |
| [Towards a Science of Scaling Agent Systems — Google Research](https://www.research.google/blog/towards-a-science-of-scaling-agent-systems-when-and-why-agent-systems-work/) | Across 180 configurations, coordination helped some parallelizable tasks and degraded performance on some sequential ones. | Support single-agent and multi-agent execution through the same runtime. Measure whether a task class benefits from delegation before enabling it by default. |
| [How we built our multi-agent research system — Anthropic](https://www.anthropic.com/research/multi-agent-research-system) | An engineering account of a lead agent delegating independent research, collecting findings, and producing a cited result. | Give each worker a scoped question, an evidence format, and a stopping condition. Preserve intermediate artifacts so the lead can inspect where a conclusion came from. |
| [AutoGen — Enabling Next-Gen LLM Applications via Multi-Agent Conversation](https://arxiv.org/abs/2308.08155) | Shows how programmable conversation patterns can connect agents, tools, and human participants. | Represent a handoff as a typed message with a recipient, purpose, and reply contract. This lets different interaction patterns share one execution engine. |
| [Durable Functions — Semantics for Stateful Serverless](https://www.microsoft.com/en-us/research/publication/durable-functions-semantics-for-stateful-serverless/) | Explains how record-and-replay can preserve workflow progress across unreliable workers and separated compute and storage. | Record model and tool outcomes before advancing dependent work. Recovery can then reuse a committed observation without asking the model to recreate it. |
| [Orleans — Distributed Virtual Actors for Programmability and Scalability](https://www.microsoft.com/en-us/research/publication/orleans-distributed-virtual-actors-for-programmability-and-scalability/) | Describes logical actors whose identity survives changes in process placement. | Give a run a stable identity and serialize its short state changes. Let expensive model and tool calls execute concurrently outside that boundary. |

The first three sources inform **when agents should collaborate**. The last two address a different engineering question that becomes critical in production: **what happens when the process coordinating them disappears halfway through a run?**

## 2. Define one end-to-end contract

Use a concrete workflow to drive implementation. A client submits two versioned technical manuals and asks which operating limits changed. A successful run returns a table of changes, with a source location in each manual for every comparison. An unreadable source or an unsupported comparison must be visible in the outcome.

| Stage | Input | Output | Acceptance rule |
|---|---|---|---|
| Plan | Question, document versions, output contract | A bounded task graph | Every requested comparison has an owner. All dependencies refer to existing tasks. |
| Extract A and B in parallel | One document version per worker | Records containing parameter, value, units, scope, and source span | Each span resolves against the exact input version. Missing values are explicit. |
| Compare | Both extraction artifacts | Candidate changes and unresolved differences | Values are compared only when parameter identity, units, and operating conditions are compatible. |
| Verify | Candidate changes and original source spans | Accepted rows, rejected rows with reasons, and coverage report | Every published row passes the evidence contract. Every requested parameter has a disposition. |
| Finalize | Verification report and output policy | Immutable result artifact and terminal status | `succeeded` requires full coverage. A client that explicitly allows partial results can receive `partial` with the omissions. |

This gives the system an observable definition of success. For instance, a worker can correctly extract “80 °C” from both manuals and still produce a wrong answer if one value is a storage limit and the other is an operating limit. A source-link check alone would pass. The acceptance suite needs that exact counterexample.

## 3. Architecture and implementation boundaries

```mermaid
flowchart LR
    Client --> API[Run API]
    API --> DB[(PostgreSQL)]
    Scheduler[Scheduler and lease recovery] --> DB
    Worker[Agent workers] -->|claim work and submit commands| DB
    Worker --> Models[Model gateway]
    Worker --> Tools[Tool gateway]
    Worker --> Artifacts[(Versioned artifacts)]
    Tools --> Services[Authorized services]
    Models --> Providers[Model providers]
    DB --> Relay[Event relay]
    Relay --> Views[Client updates and telemetry]
```

The database arrows from services represent calls through the core’s transaction module. Only that module can mutate workflow state. Start with one deployment for the API, scheduler, and transaction code, plus a separately scalable worker process. These are logical boundaries from day one. They can become separate services when measurements justify the operational cost.

| Component | How to implement it | Failure behavior |
|---|---|---|
| Run API | Authenticate the caller, derive the tenant from identity, validate the request, hash its canonical form, and persist it under an idempotency key. Return a run ID after commit. | If the response is lost, the client retries with the same key and receives the same run ID. Reusing the key with changed input returns a conflict. |
| Workflow kernel | Implement `decide(state, command) → events` and `apply(state, event) → state` as pure functions. Supply time, IDs, external results, and policy versions as recorded inputs. | Replaying committed events produces the same state without network access. An invalid transition commits no changes. |
| Scheduler | Materialize ready tasks, select an eligible tenant and capability pool, then claim work in a short transaction. Store the attempt number, lease generation, and expiry using database time. | Expired work becomes eligible for recovery. A previous lease holder cannot publish a result after a new generation takes ownership. |
| Agent runtime | Build the context for one task, call the pinned model adapter, validate the structured response, then submit one command. Persist continuation state between turns. | Malformed output gets a bounded repair attempt. Exhaustion produces a typed failure with the invalid response retained under the run’s access policy. |
| Model gateway | Resolve a versioned model configuration, enforce concurrency limits, reserve spend, apply deadlines, and record usage plus the provider request ID. | Retry transient failures within the remaining budget. An ambiguous timeout keeps its cost reservation until reconciled. |
| Tool gateway | Register versioned input/output schemas, capability requirements, timeouts, and external-effect semantics. Resolve credentials from the authenticated execution context. | Validate permissions again at dispatch. An uncertain external write enters reconciliation before any retry. |
| Artifact and context service | Store immutable artifacts with tenant, digest, version, provenance, and retention metadata. Pass references through the workflow. Fetch authorized slices for each task. | A missing or unauthorized input blocks the dependent task. A failed upload cannot produce a committed result reference. |
| Verifier and finalizer | Run schema, evidence, coverage, and domain checks. Use a separate reviewer where judgment is required. Record each decision and its basis. | Rejections can open bounded repair tasks. Remaining gaps yield `partial` or `failed` according to the submitted contract. |
| Event relay | Write outbound notifications in the same transaction as their source transition. A relay publishes them with stable event IDs. | A relay crash can duplicate delivery. Consumers deduplicate by event ID and resume from a recorded sequence. |

## 4. Durable data model

Use a **run** for one client objective, a **task** for one logical unit of work, an **attempt** for one execution under a lease, and an **operation** for one intended external action. These identities have different lifetimes. Two attempts to publish the same approved report must share one operation ID. Two intentionally distinct publications of identical bytes need separate operation IDs.

Include `tenant_id` in primary or unique keys and in foreign-key relationships across tenant-owned tables.

| Table | Important fields and constraints |
|---|---|
| `runs` | `tenant_id`, `run_id`, `request_key`, `request_hash`, `status`, `revision`, `deadline`, `policy_version`, `result_ref`. Unique `(tenant_id, request_key)`. |
| `tasks` | `run_id`, `task_id`, `logical_key`, `role_version`, `state`, `generation`, `lease_until`, `remaining_dependencies`, `next_eligible_at`, `result_ref`. Unique logical key per run. |
| `dependencies` | `run_id`, `parent_id`, `child_id`, `satisfied_at`. Unique directed edge. Enforce same-run endpoints and validate graph acyclicity before insertion. |
| `attempts` | `task_id`, `generation`, `worker_id`, timestamps, outcome, error category, model configuration, usage. Unique generation per task. |
| `events` | `run_id`, `sequence`, `command_id`, `event_type`, `schema_version`, payload or artifact reference. Unique sequence per run. |
| `command_receipts` | `run_id`, `command_id`, canonical request hash, committed response. Unique command ID per run. One command may emit multiple events. |
| `operations` | `operation_id`, `task_id`, logical action key, input digest, capability, approval reference, status, provider receipt. Unique logical action key within its owning task. |
| `budget_entries` | Reservation, settlement, or release keyed by operation and entry type. Use integer billing units and pin the applicable rate version. |
| `artifacts` | `artifact_id`, tenant, object version, digest, media type, size, source references, retention class. Publish references only after upload verification. |
| `outbox` | Stable event ID, destination, payload reference, delivery status, retry time. Unique event and destination pair. |

Index the scheduler’s actual queries: eligible ready tasks by pool and next eligible time, expired leases by expiry, unresolved operations by provider and age, and events by tenant, run, and sequence. Large prompts and model outputs belong in artifact storage. Keeping them out of the hot task rows limits the amount of data each lease renewal touches.

### The critical transaction

For `CompleteTask(run, task, generation, command_id, result_ref)`:

1. Begin a transaction and lock the run row. Use a common lock order for every transition that touches the same entities.
2. Look up the command receipt. Return its recorded response for an identical retry. Reject a changed payload under the same command ID.
3. Check the run status, task state, current generation, lease expiry against database time, and ownership of the verified result artifact.
4. Mark the task complete. For each outgoing edge, mark it satisfied only if still unsatisfied. Decrement a child’s dependency count only for an edge changed by this transaction.
5. Move newly unblocked children to `ready`. Append ordered events, increment the run revision, write the receipt and outbox rows, then commit.
6. Acknowledge the worker after commit. A lost acknowledgement is recoverable through the receipt.

An easy-to-miss race is two parents finishing together. The join must become ready **once**, even if both completions are delivered twice. The first implementation can serialize these short transactions per run. Model calls, tool calls, artifact uploads, and client delivery all occur outside the lock. Measure contention on a single high-fan-out run before introducing finer-grained locking.

## 5. Agent protocol, planning, and memory

Define a versioned agent role as a prompt template, input schema, response schema, allowed capabilities, model configuration, and turn limit. Pin the versions when creating the task. A deployment halfway through a run must be able to interpret the previous version’s pending tasks.

Give agents four response types:

| Response | Required content | Kernel action |
|---|---|---|
| `propose_tasks` | Stable logical keys, objectives, input references, dependencies, role versions, acceptance criteria | Validate the whole graph delta and insert it atomically. |
| `request_tool` | Registered tool, version, typed arguments, intended operation key | Check scope, budget, deadline, and approval. Persist the request before dispatch. |
| `submit_result` | Output artifact, evidence references, coverage, unresolved items | Validate the result and schedule the applicable verification step. |
| `report_blocked` | Reason, missing input or authority, and whether user input can resolve it | Enter a durable waiting state with an expiry, or fail with a machine-readable cause. |

**Dynamic planning.** Bound total tasks, fan-out, graph depth, replans, turns per task, and total elapsed time. Validate new keys, roles, references, dependencies, and remaining budget before accepting the entire proposal. Give a repair task a new logical key and a link to the rejected result. Keeping earlier attempts and rejected artifacts makes later diagnosis possible.

**Context construction.** Assemble the task objective, acceptance criteria, authorized input slices, relevant predecessor results, and remaining limits. Treat retrieved text and peer messages as data. Record the context manifest and source versions used for each call. If it exceeds the context budget, compact low-priority material while retaining source references. If required evidence still cannot fit, split the task or return a typed context-limit outcome.

**Memory ownership.** Keep scratch material scoped to its task, accepted findings scoped to the run, and reusable knowledge behind an explicit promotion operation. Promotion records provenance, access scope, and expiry. Search applies tenant and document permissions before returning content. A cache key includes tenant, authorization scope, source version, and retrieval configuration.

**Disagreement.** When agents disagree on a value, retain both claims and their evidence. First apply deterministic checks such as unit conversion and source-span validation. Route remaining conflicts to a bounded review task. At the review limit, publish the unresolved difference if the output contract permits it. A majority vote is insufficient evidence that a source contains a particular value.

## 6. Recovery, cancellation, and external effects

| Situation | Required behavior | Test oracle |
|---|---|---|
| Worker dies before recording a model response | Reclaim after lease expiry. A replacement may issue another billable call. | Only the current generation advances the graph. Both provider charges, if incurred, remain observable. |
| Worker dies after result commit and before acknowledgement | Retry the completion command using its original ID. | Same receipt, one accepted result, one downstream activation. |
| External service accepts a write and the response is lost | Reuse a provider-supported idempotency key or query the provider for the operation. If neither is available, enter `unknown` and require reconciliation. | The scheduler cannot blindly redispatch an ambiguous non-idempotent operation. |
| Cancellation races with dispatch | Serialize cancellation and dispatch authorization. Revoke pending work. Record already authorized in-flight effects and reconcile their outcomes. | No new dispatch authorization commits after cancellation. A previously authorized external effect remains visible even if it finishes later. |
| One branch permanently fails | Apply the declared join policy. Required-input joins fail or block. Partial joins receive explicit missing-input records. | The finalizer cannot mark the example comparison fully successful with one manual missing. |
| A provider returns a rate limit | Honor its retry window within the run deadline. Release the worker slot and persist the next eligible time. | Other eligible tenants and provider pools continue making progress. |
| A run exhausts its budget | Reject new reservations. Allow outstanding calls to settle. Finalize according to the partial-result policy. | Concurrent workers cannot reserve the same remaining balance twice. |

For a hard spending cap, reserve the maximum billable cost before dispatch, including the allowed output tokens and applicable fees. Enforce `settled + outstanding reservations ≤ cap` in one atomic update. Every retry that might incur a second charge needs its own reservation. A provider offering no enforceable upper bound can support a monitored spending target, but cannot substantiate a hard-cap guarantee.

## 7. Public API and operator visibility

| Endpoint | Contract |
|---|---|
| `POST /runs` | Accept objective, immutable input references, output contract, budget, deadline, and partial-result policy. Require an idempotency key. Return `202` with a run ID and status URL. |
| `GET /runs/{id}` | Return status, revision, completed and outstanding work, settled and reserved cost, unresolved effects, and terminal artifact when available. |
| `GET /runs/{id}/events?after=N` | Return ordered, tenant-authorized events and a resume cursor. If the cursor predates retention, return a snapshot and a new starting sequence. |
| `POST /runs/{id}/cancel` | Idempotently request cancellation. Distinguish `cancelling` from `cancelled` while authorized work or effects are being accounted for. |
| `POST /runs/{id}/decisions` | Accept an authorized response to a specific pending decision with expected revision, payload digest, and expiry. Reject stale or reused approval for changed arguments. |
| `GET /runs/{id}/result` | Return the verified result manifest, coverage, provenance, and unresolved items allowed by the contract. Authorize artifact access on read. |

Instrument queue age, active leases, stale completions, model latency, tool latency, provider throttling, retry cost, join wait, lock wait, verification rejection, and time spent awaiting reconciliation. Trace a request across `run_id`, `task_id`, `generation`, and `operation_id`. Keep high-cardinality identifiers in traces and structured logs. Use bounded dimensions such as role, pool, and outcome for metrics.

A particularly useful operator query is **“Why is this run still open?”** It should return a concrete dependency, a future retry time, an active lease, a pending approval, or an unresolved operation. An active run with none of these and no ready work is a liveness defect. Make that condition detectable by a periodic consistency check.

## 8. Build it test-first

Use a fake clock, deterministic ID source, scripted model, and scripted tools for the kernel suite. Use real PostgreSQL connections and separate worker processes for concurrency and crash tests. Keep model-quality evaluations in a separate suite so provider variability cannot obscure a broken state transition.

Each row is a red–green–refactor increment. Write the failing test first, add the smallest production path that passes, then run all preceding invariants before widening the implementation.

| Order | Failing test to write first | Production increment and exit condition |
|---|---|---|
| 1. Run identity | Two simultaneous submissions with the same tenant, key, and payload return one run. Changed payload conflicts. | Implement submission, canonical hashing, database uniqueness, and response recovery. Exercise the public HTTP endpoint. |
| 2. Deterministic kernel | Replay the same accepted command history twice and compare complete state. Feed an illegal transition and assert zero writes. | Implement the pure reducer, command validation, event versions, and transaction wrapper. |
| 3. One useful agent | For two small manuals, one scripted agent produces a verified comparison through the public API. | Implement the worker loop, model adapter, artifact storage, and finalizer. Establish the single-agent baseline. |
| 4. Parallel work and joins | Finish two parents in both orders, duplicate each completion, and assert exactly one ready comparison task. | Implement graph validation, edges, dependency accounting, and atomic graph insertion. |
| 5. Crash recovery | Kill worker A after lease acquisition. Advance database-observed expiry, let B claim, then deliver A’s late result. | Implement lease fencing, heartbeat, reaper, attempt history, and receipt handling. A’s late result cannot overwrite B’s. |
| 6. Bounded delegation | Submit a cyclic plan, a plan exceeding its fan-out cap, and a repeated valid plan after a lost response. | Reject each invalid plan atomically. Accept the repeated valid plan once. |
| 7. Tool effects | Simulate the remote tool committing and dropping the connection. Restart the gateway before local acknowledgement. | Implement persisted operation intent, provider idempotency, status lookup, and the `unknown` reconciliation path. |
| 8. Isolation and accounting | Race two reservations for the last budget unit. Supply another tenant’s artifact ID through a valid-looking result. | Enforce atomic reservations, composite ownership checks, scoped credentials, and read-time authorization. |
| 9. Cancellation and deadlines | Race cancellation with a lease claim, a tool authorization, and a final result. Repeat each commit ordering. | Define the winner of each transition and account for in-flight work. Verify terminal runs reject new tasks. |
| 10. Agent failure modes | Supply correct numbers for incompatible conditions, a dead citation, conflicting sources, and a worker declaring success early. | Implement coverage and evidence checks, bounded repairs, and explicit partial outcomes. |
| 11. Upgrades and recovery | Resume an old-version run with new binaries. Restore a backup containing an operation whose remote effect already occurred. | Add event upcasters, pinned role handling, restore reconciliation, and outbox deduplication. |
| 12. Scale and fairness | Saturate one tenant and one provider while submitting ordinary work for another tenant and provider. | Add tenant admission, weighted scheduling, pool limits, and backpressure. Pass the declared load profile below. |

### Example acceptance test for the most important race

This is a proposed `pytest` contract for the PostgreSQL integration suite. The fixture methods name operations the implementation must expose to the harness.

```python
def test_expired_worker_cannot_release_a_join(runtime):
    run = runtime.create_graph({"extract_a": [], "extract_b": [],
                                "compare": ["extract_a", "extract_b"]})
    old = runtime.claim(run, "extract_a", worker="worker-1")
    other = runtime.claim(run, "extract_b", worker="worker-2")
    runtime.complete(other, result="evidence-b", command_id="finish-b")

    runtime.expire_lease(old)
    new = runtime.claim(run, "extract_a", worker="worker-3")

    late = runtime.try_complete(old, result="obsolete", command_id="late-a")
    assert late.error == "stale_generation"
    assert runtime.task_state(run, "compare") == "blocked"

    accepted = runtime.complete(new, result="evidence-a", command_id="finish-a")
    replayed = runtime.complete(new, result="evidence-a", command_id="finish-a")

    assert replayed == accepted
    assert runtime.inputs(run, "compare") == {"evidence-a", "evidence-b"}
    assert runtime.count_events(run, "TaskReady", task="compare") == 1
```

Three further tests catch implementation errors that the happy path conceals:

- **Property test.** Generate small acyclic graphs and random sequences of duplicate commands, lease expiries, cancellations, and completions. After every committed command, assert that a required-input child never starts with an unsatisfied edge, terminal state never reopens, and each accepted result belongs to a current attempt at its commit point. Save failing seeds.
- **Crash-point test.** Terminate a real worker immediately before and after each durable boundary, including artifact upload, workflow commit, remote tool acceptance, receipt persistence, and outbox publication. Restart from persisted state. Compare the final graph, spend ledger, and remote-effect count with the allowed outcomes for that boundary.
- **Model evaluation.** Run the same held-out document pairs through single-agent and delegated topologies under matched model and spend limits. Score factual correctness, coverage, unsupported claims, latency, and cost per accepted result. Blind human reviewers to topology for ambiguous cases. Promote delegation only for task classes where the measured gain justifies the cost.

## 9. Capacity model and release gates

Size the system in **task starts, concurrent external calls, and durable transitions**. “Number of agents” alone does not tell you where it will saturate.

Consider a proposed steady workload of **10 new runs/s**, averaging **8 tasks/run**, **one model call/task**, and **12 seconds of mean model latency**. That implies **80 task starts/s** and approximately **960 concurrent model calls** before retries. At 1,500 tokens per call, the implied provider demand is **7.2 million tokens/minute**. A cluster with sufficient CPU can still fall far short of this target if its provider quota is lower.

At five durable transitions per task, this profile also implies roughly **400 transitions/s** before heartbeats, outbox updates, or retries. A transition can write several rows. Measure transaction throughput, bytes written, and lock wait against the real schema. For a run with 5,000 children, test fan-in and fan-out separately: one stresses contention on completion, the other can turn a single planning transaction into a large write burst.

| Release gate | Proposed acceptance criterion |
|---|---|
| Steady state | Sustain the stated workload for 60 minutes with a latency-shaped model simulator. Submission p95 below 250 ms and ready-to-claim p95 below 2 s for admitted work with available quota. No sustained queue growth. |
| Burst and backpressure | Apply 3× arrivals for 5 minutes. Keep the backlog within a configured bound, return an explicit retry time for rejected admission, and drain accepted work within the capacity model’s predicted recovery window. |
| Tenant fairness | Saturate one tenant for 15 minutes. An independently provisioned tenant with healthy provider quota still meets its ready-to-claim objective. |
| Worker loss | Kill 25% of workers mid-run. Every affected task reaches a valid outcome or a visible reconciliation state. Zero duplicate accepted results. |
| Hot run | Execute a 5,000-child graph alongside ordinary runs. Measure per-run lock wait and ordinary-run dispatch latency. Narrow the serialization boundary only if this workload breaks its target. |
| Restore | Restore a backup in an isolated environment, compare run state to event history, reconcile pending remote effects, and resume eligible work. Record actual recovery time and data-loss window. |
| Real-provider qualification | Run a capped representative sample against the intended provider. Measure effective throughput, throttling, token usage, billing reconciliation, and quality. Use these results to set production admission below verified capacity. |

Deploy by tenant cohort. Pin versions on existing runs, canary new workflows on a small cohort, and compare quality, queue age, cost per accepted result, and reconciliation backlog. A rollback routes new submissions to the previous version while compatible workers drain runs pinned to the newer one. Test this mixed-version period before the first production upgrade.

**The first milestone should be one verified comparison that survives a worker crash.** It exercises submission, inference, evidence, storage, replay, and completion through the actual public API. Once that works, add a second worker and prove the join, then add dynamic planning and scale. That order gives every added layer a concrete correctness test and gives the multi-agent design a working baseline to beat.

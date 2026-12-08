# Downstream display monitor

Pages, Mathesis and the public paper catalog call the SHA-pinned reusable
`display-monitor.yml` workflow. Their `.github/display-monitor.json` files own
public probes, repair targets, permitted paths and verification commands.

An hourly or post-deployment run loads real public pages in an isolated browser
and checks bounded JSON contracts. Healthy runs use no model. A manual
`verify_model` run also exercises the existing Omega Live Ops model route, then
repairs a disposable broken reader through the actual verification and fresh
review stages. That acceptance fixture never publishes a PR.

Healthy wake-ups do not use the model. Model work reserves its attempt in the
public observation artifact before the repair job starts. That artifact carries
the prior serialized run's history: at most two sessions per UTC day, and at most
one session for the same failed-probe fingerprint in 24 hours, across source
updates. Manual model acceptance shares both limits. Failed/no-fix/timed-out
attempts still consume their reservation. Re-running a job cannot reuse its
original reservation. Missing, corrupt or expired history closes model admission
and leaves public inspection available. A healthy legacy observation can seed
the initial rollout. Reservation artifacts last fourteen days; patch artifacts
still expire after two days.

Native admission can recover a chain of failed history reads without clearing a
live reservation. It checks up to 300 runs, reads each saved observation and
independently reads that attempt's complete GitHub job inventory. A complete
ledger is reused unchanged. Otherwise, recovery requires a continuous window
of at least 24 hours plus five minutes of clock allowance in which every
observation explicitly denied admission and every repair job was skipped. The
new ledger retains the artifact identities and observation digests that establish
that window. Missing, expired, ambiguous or incomplete evidence keeps admission
closed. A skipped job alone cannot refund a saved reservation. Reruns retain
their original attempts, and recovery does not waive daily or incident limits.
Other consumers receive this behavior only when they update their shared pin.

Every Codex HTTP request passes through a trusted local gateway outside its
writable workspace. Repair, independent review and disposable acceptance share
one locked request ledger per job: twelve upstream requests, 128 KiB per request,
512 KiB cumulative request bytes, and 4,096 output tokens per request (including
reasoning within the Responses output limit). The gateway fixes the model,
disallows server-side conversation accumulation and hosted billable tools, and
never retries an uncertain response. Codex receives a disposable loopback token;
the actual NyxID model key stays in the gateway. Multi-agent execution and client
request/stream retries are disabled. Model invocations remain ephemeral and have
the existing eight-minute timeout. These are usage bounds, not a dollar cap or a
statement that the model service is free; pricing remains with the provider.

The native `display-monitor-model-config` binary owns the fixed Codex execution
configuration. Tool outputs retained in context are limited to 1,024 tokens.
Its instructions require narrow source reads, use of the preserved observations,
and an explicit no-fix outcome for transient failures or missing evidence. This
reduces context growth during source inspection; the existing 128 KiB gateway
limit still refuses oversized requests. It does not enlarge or replace budgets or
grant outbound network access. The remaining Python model adapter only writes
the native configuration and invokes the existing execution stages.

Before every model call, trusted commands prove both read-only and workspace-write
execution, including rejected writes outside the workspace and rejected outbound
network access. The repair job installs Ubuntu's distribution `bubblewrap` and
loads its `bwrap-userns-restrict` AppArmor profile following the
[Codex Ubuntu setup instructions](https://learn.chatgpt.com/docs/sandboxing).
This applies only to that disposable monitor runner. The filesystem and network
checks fail closed; a returned model message alone does not establish execution
readiness.

For an anomaly, an ephemeral Codex proposes one small patch in the responsible
registered repository. It receives only the caller's model key. Registered
commands and a fresh read-only Codex review must pass. A separate trusted job
validates the inventory, base SHA and producing run/attempt before submitting a
PR. Neither code execution nor candidate verification receives a GitHub write
credential. The reusable code is held outside the model's writable workspace.

Own-repository repair PRs use the repository token or a configured repository-bound
NyxID GitHub route. A later run can merge those monitor-created PRs only after
their producing run and actual GitHub PR checks pass.
Existing approval or branch requirements remain effective. Upstream patches are
PRs for their owners to merge; the monitor never merges them.

Cross-repository submission uses `NYXID_MONITOR_GITHUB_KEY` with explicit
`github_service` registrations. Each service's upstream URL is fixed to one
GitHub repository. The key allows only those services and the required Git/PR
operations; upstream merge operations are excluded. Per-agent bindings reuse
the already encrypted GitHub credential without reading or exporting it. These
publication keys are independently revocable and never reach model execution.
The credential's existing GitHub account remains the published PR author; the
registered `publisher_login` and original run bind local automatic reconciliation.
Model keys are owned by Omega Live Ops; these GitHub bindings remain with the
owner of the existing GitHub connection rather than copying that credential.

Alternatively, submission can use `DISPLAY_MONITOR_PR_TOKEN`, a GitHub App
installation token or fine-grained credential limited to the explicitly
registered repositories with contents/PR write permissions. It is available
only in the submission job. The caller's built-in token cannot grant rights in
another repository. Without this credential, an upstream candidate remains a
two-day run artifact and the submission reports the missing authorization.
The monitor never substitutes an organization administrator session or exports a
broad personal token. The model secret is `NYXID_MONITOR_KEY`, issued independently
per caller under Omega Live Ops, proxy-only for its existing Chrono LLM service.

Research manuscripts, review and trust decisions, mail, DOI deposits, private
records and core trureturing/requests writes are outside scope. Consumer display
bugs are fixed locally. Outreach or another explicitly registered display
dependency receives a PR when its public integration code owns the fault.
Unsupported scientific/source changes retain their actual missing prerequisite
rather than fabricating a code fix or starting another research task.

The only durable incident/repair records are the normal PR and its GitHub run.
Patch artifacts expire after two days. A stable probe-set fingerprint deduplicates
the same incident. Published bytes, actual workflow completion and served-page
observations remain different evidence; a model PASS is not a deployment receipt.

Run `cargo test --locked --manifest-path monitor/Cargo.toml`,
`python3 -m unittest discover -s monitor/tests -v` and
`node --check monitor/browser.cjs` for this component's checks. External commands
and GitHub mutations are mocked in the unit tests; production probes and hosted
workflow runs separately establish actual transport/browser behavior.

## Native observation and incident admission

The scheduled inspect job builds `monitor/Cargo.toml` and executes the native
`display-monitor` command. Public probes, browser-result completeness, material
binding, workflow evidence and incident admission run in Rust. Browser rendering
remains the existing Playwright adapter. All three registered consumers pin the
shared workflow revision; a shared change affects them only after a pin update.

A failed workflow observation carries its exact run, source revision, failed job
and failed step into the sandbox. The model sandbox keeps network access denied;
its prompt no longer relies on fetching that missing identity itself. A spent
reservation remains spent. A later day may retry the same unresolved incident
after 24 hours, still at most two sessions per day and never on a rerun attempt.
The original seven-day suppression cannot strand an unsuccessful diagnosis.

A failed freshness check also retains the successful receipt's timestamps and
up to twelve recent runs in the same registered workflow/event/branch scope,
including queued and cancelled runs. It separately reports the active run's
current steps and the most recent actual failure's failed steps. In-progress
jobs are not labelled failed. Job/step omissions and unavailable context remain
explicit, and supplemental context never changes health or incident identity.
These are GitHub run/event identities; a checkout step may select another
revision. Only bounded public metadata is supplied, without job environments or
raw logs, and no URL from a workflow response is followed.

The repair, review and PR submission stages still use the existing Python
implementation. They are not a completed Rust migration. Their next extraction
should preserve patch scope, original operation identity and exact check receipts
as Rust policy with explicit process/network adapters. No Python wrapper is
introduced by this observation cutover.

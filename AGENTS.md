# RSCode agent instructions

This repository is MetalCode, a macOS distribution of RSCode. Read [MetalCode](#metalcode) at the end first: where it differs from the RSCode rules below, it wins.

RSCode is a Rust/GPUI port of VS Code 1.151.0 (README.md). Upstream VS Code is a checkout in `upstream/` (`VSCODE_SRC`), never edited: the upstream changes the port needs are `port/patches/*.patch` and `port/product.json`.

The owner's message wins over this file. This file wins over a skill, a document and a comment in the code: where two of them disagree, follow the higher one and name the disagreement in the report.

Three ways to lose work or leak it:

- Never edit `upstream/`. A change the port needs there is a file in `port/patches`.
- Never touch another session's worktree (`git worktree list`), and never push to `main` unless the owner asked for it.
- The repository is public: no credentials, personal data, host names or internal links in code, commits, pull requests or docs. Name a secret by its variable, never by its value.

The port's state, about 1 MB: search it with `rg`, never read it whole.

- The ledger, the one source of truth. `port/ledger.md`, the open work: decisions, milestones with their "done when" checks and status; `port/ledger/done.md` the closed work. `port/ledger/units/<area>.md`, the Units table: one row per upstream unit with its milestone, status, open gaps and the narrowest check that proves it (`rg -n '^\| workbench/contrib/scm ' port/ledger/units`). A gap leaves its cell and an item turns `done` and moves to `done.md` in the commit that closes it; `bun port/tools/ledger-check.ts` checks the tables agree. A row that tracks a GitHub issue names it as `rscode#N`; `bun port/tools/ledger-issues.ts` lists where the rows and the issues disagree.
- `port/notes.md`: decisions, traps and findings per milestone, reached from the ledger rows (`rg -n '^## ' port/notes.md` lists its sections).

How the code is built, read before the first edit in an area:

- `ARCHITECTURE.md`: the crates, the processes, the path of a key and of a frame, the invariants. Read it before a change that crosses a module or adds one.
- `docs/README.md`: the table from the code a change touches to the area document to read, the table of shared helpers to reuse before adding one, and the libraries that differ from the stock ones.
- `docs/recipes.md`: the steps to start a task, close a gap, add a command, answer a host call, cover every surface and ship.
- `GLOSSARY.md`: the port's own words (unit, gap, verified, lane, gate). Use them as defined, in reports, commits and test names.
- `docs/memory-safety.md`: read before a change to `unsafe` code, FFI, a raw pointer or a `Send`/`Sync` impl.
- `docs/performance.md`: read before a change to a `render`, `key_context`, a list row, tokenization or startup.

Rules:

- Port 1:1: match upstream 1.151.0's behavior, look and tests, citing the upstream file. A difference is a decision in `port/notes.md` or a ledger row that is not `verified`.
- Use `port/tools/studio '<cmd>'` for builds and tests when you have SSH access to the Studio. Without access or if the Studio is unreachable, build locally and run non-GUI tests directly (see [Testing](docs/testing.md)). Run GUI tools on the Studio with `port/tools/studio --lane '<cmd>'`.
- Run tests with `port/tools/cargo-test [-p <crate>] <filter>`, and every other cargo command as `cargo gc <cmd>` (bounds `native/target`): only failures and summaries, and a filter that matches nothing fails.
- Markdown: one paragraph per source line, no hard wrapping.
- Whenever you update `README.md`, check that all information on rscode.app (`site/`) is current, including coverage, benchmarks, versions, supported platforms and download links. Update any stale information in the same change.
- UI labels use title-style capitalization, as upstream's.
- Remove temporary files and scripts made while working.
- Release channel by tag: a version or tag ending in `-insider` (`v1.148.0.1-insider`) is a pre-release, published as a GitHub pre-release; one without it (`v1.148.0.1`) is latest (stable), published as GitHub's latest release.
- Benchmarks by release, from the release after 1.150.0.1: each release's GitHub notes carry the `port/tools/bench` table of that build against VS Code and Zed, with the commit, the date and the machine load; the README's Benchmark section holds no numbers, only a link to the notes of the latest release (`https://github.com/rokartur/rscode/releases/latest`). `port/results/benchmark.md` keeps the raw samples.
- `unsafe` only in `app` and `exthost`, each block under a `// SAFETY:` comment that names the fact it relies on, its file a row of the inventory in `docs/memory-safety.md`. The check: `cargo gc clippy --workspace --all-targets --locked -- -D warnings`.
- Speed and memory are the product: the goal is the fastest editor there is, ahead of Zed on every benchmark and lowest in RAM, with every VS Code feature (`docs/performance.md`). Every change picks the design that costs the least time and memory; one that makes a measured number worse names it and why in the report.
- No I/O and no work in proportion to the whole document or tree on the main thread in a hot path. A change to a hot path reports the numbers of its gate (`docs/performance.md`) from before and after.
- Multi-session macOS acceptance rule: every PR must reduce or keep invariant the marginal physical footprint per additional open session (target: < 80–110 MiB/session across 6 simultaneous repos via `SESSIONS=6 port/tools/bench` and `port/tools/bench-sessions-check.ts`) without breaking any VS Code compatibility tests.
- Before writing a piece that is new to the project from scratch, read how 2 or 3 open-source projects do it, and name them with the choice in `port/notes.md`.
- Documents cite code as a path plus a symbol, never a line number. After a rename, a move or a deleted symbol: `bun port/tools/docs-check.ts`.

## Agent skills

### Issue tracker

GitHub Issues in `rokartur/rscode` via `gh`. See `docs/agents/issue-tracker.md`.

### Pull requests

Open every pull request through `.agents/skills/pr/SKILL.md`, the repo's own `pr` skill. It replaces the global one here, because it adds the `rscode` remote and the labels the review bot leaves to a person. It asks `rokartur-review` for review only when the user asks.

### Triage labels

`needs-triage`, `needs more info`, `ready-for-agent`, `ready-for-human`, `wontfix`. See `docs/agents/triage-labels.md`.

### Domain docs

Single-context: `GLOSSARY.md` at the root, extended by `/domain-modeling` when a term is resolved; decisions in `port/notes.md`. See `docs/agents/domain.md`.

## MetalCode

This repository is MetalCode, a macOS distribution of RSCode. The remote `origin` is RSCode (`rokartur/rscode`); `metalcode` is MetalCode (`fabriziosalmi/metalcode`), a public repository. The rules here win over the RSCode rules above where they differ.

Repository and branches:

- `main` on `metalcode` is the only long-lived branch. A ruleset protects it: no force push, no deletion, every change through a pull request.
- One branch per piece of work: `fab/<topic>` from `main`, in its own worktree (`git worktree add ../<checkout>-<topic> -b fab/<topic> main`), merged through a pull request. GitHub deletes the remote branch after the merge; remove the worktree and the local branch (`git worktree remove`, `git branch -d`). Each worktree builds in its own `native/target`: never point two checkouts at one target directory.
- Upstream sync: a branch `sync/<VS Code version>` from `main` that merges `origin/main`, through a pull request like any other change. What the merge drops from MetalCode goes in `port/notes.md`.
- The history before the repository went public was rewritten to remove local paths. Never push a branch made from the old history; base every branch on the current `main`.

Issues and pull requests:

- MetalCode's own issues and pull requests live in `fabriziosalmi/metalcode`. A ledger row that names `rscode#N` still means an issue in `rokartur/rscode`.
- Open pull requests with `.agents/skills/pr/SKILL.md`, but push to `metalcode` and open them against `fabriziosalmi/metalcode`, not the `rscode` remote the skill names.
- A fix that RSCode needs too is best proposed to RSCode as well, so the next sync brings it back.

Build, test and CI:

- There is no Studio for MetalCode: build and test locally (`port/tools/cargo-test`, `cargo gc ...`). The rules above about `port/tools/studio` apply only where a Studio is reachable.
- CI (`.github/workflows/ci.yml`) runs on every pull request and every push to `main`, as RSCode's. The release workflows (`macos.yml`, `windows.yml`, `microsoft-store.yml`) run by hand only.
- `site/` is RSCode's website (rscode.app). MetalCode does not publish it, so the rule to update `site/` with `README.md` does not apply here.

Releases:

- MetalCode ships macOS on Apple silicon only. `port/product.json` `release` is bumped in a pull request first.
- A release is built from a commit of `main` whose CI run is green, after `cargo gc clippy --workspace --all-targets --locked -- -D warnings` and the workspace tests pass on that commit locally too. `port/tools/package-app` with `IDENTITY` (a Developer ID Application identity) and `NOTARIZE=1` signs, notarizes and staples it; `spctl -a -vv` must report `source=Notarized Developer ID` before it is published.
- The tag `v<display version>` goes on that commit. The release notes list the changes since the previous release, say how the build is signed, and carry a benchmark of the build against the previous release, both started from the same location (a bundle outside `/Applications` opens its first window later). They name a reduced benchmark as reduced.
- Release archives, backups of installed builds and measurement runs stay outside the repository, never under `native/target`.
- Public text names no machine, host, local path or private tool: describe hardware by model (Mac mini M4, 16 GB).

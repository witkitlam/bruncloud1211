<div align="center">

# BurnCloud

![Rust](https://img.shields.io/badge/Built_with-Rust-orange?style=for-the-badge&logo=rust)
![License](https://img.shields.io/badge/License-MIT-green?style=for-the-badge)
![Platform](https://img.shields.io/badge/Platform-macOS%20Apple%20Silicon%20tested-blue?style=for-the-badge)

**Rust-native AI Gateway & Management Platform**

[Runtime Flow & ICFG Atlas](https://burncloud.github.io/) · [Issues / Planning](https://github.com/burncloud/burncloud/issues)

</div>

---

## 本机终端模式（开发验证）

终端模式可以选择 Qwen3 4B，或搜索现有模型目录，然后由 BurnCloud 检查硬件、解析模型、准备文件和运行环境，并通过本机 Router 对话。首次准备需要网络和足够的磁盘空间，不依赖 Ollama。其他目录模型是否可运行，以实际解析和硬件检查结果为准。

在项目根目录，开发者可用以下命令构建并启动（需要 Rust 开发环境）：

```bash
cargo run --no-default-features --bin burncloud -- terminal
```

选择模型后输入消息即可对话；输入 `/exit` 退出聊天。后台和已运行模型会继续保留，以便下次进入时直接连接；它们继续占用内存。后台停止或进程重启后，终端会校验已下载的模型文件并恢复服务，不重新下载模型；只有文件缺失或校验不通过才重新准备模型。需要停止后台并释放内存时运行：

```bash
cargo run --no-default-features --bin burncloud -- terminal --stop
```

模型文件和会话不会因停止后台而删除。如果启动时使用了 `--data-dir`，停止时也要传入同一个目录。当前为控制资源，同一终端数据目录一次只运行一个模型；切换其他模型前请先停止后台。

终端启动的本机推理接口要求本机凭证。凭证保存在终端数据目录的权限受限文件中，不放入模型进程环境或启动参数；Router 会带凭证访问模型，直接无凭证访问模型接口会被拒绝。

此前记录曾把 macOS Apple Silicon 的源码终端路径标为 Qwen3 4B 本机验证；当前检查未能在 BurnCloud 模型目录中找到该文件，因此这条历史记录不能作为本轮 GUI、本机模型或 Router 验收证据。普通用户安装包、Windows、Linux 和 Intel Mac 的原生使用仍未完成验收。当前命令是源码开发路径，不代表普通用户必须安装 Rust，也不代表安装包已经发布。

## What is BurnCloud?

BurnCloud is a Rust workspace for routing and operating AI API traffic. The current repository contains a unified Axum server, a data-plane router, management APIs, service/database crates, a Dioxus client, provider/adaptor code, billing/usage logic, and integration/E2E tests.

The repository is evolving quickly, so current source and executable tests are the authority for behavior.

## Current executable shape

The process entry is `crates/interfaces/cli/src/main.rs`.

- `crates/interfaces/common` preserves the legacy shared contract package pending domain-owned contract extraction; no existing type is claimed as Kernel.
- `crates/identity`, `crates/supply`, `crates/traffic`, `crates/commerce`, and `crates/trust` contain domain-owned packages.
- `crates/platform` contains configuration, lifecycle, observability, storage, and repository tooling packages.
- `crates/interfaces/server` builds the unified Axum application, while `crates/interfaces/client` contains the Dioxus client.
- `crates/interfaces/service` preserves the existing service facade, and `crates/interfaces/tests` contains integration/E2E tests.

Chat conversations are saved as plaintext JSON in the local data directory under `BurnCloud/chat-history.json` and restored at startup. The desktop client uses the current desktop user's data directory; LiveView uses the server process user's local data directory, so sessions served by the same LiveView process share that history file.

Preset model compatibility uses the minimum RAM, VRAM, and disk requirements shown in the model list. Recommended requirements and legacy built-in budgets do not raise those preset thresholds. RAM and disk requirements remain at least the actual model file size. Online discovery and reuse of verified local files follow the same rule; non-preset models retain their existing resource budgets.

`burncloud_server::create_app()` currently composes management routes, router internal endpoints, optional LiveView, and the data-plane router as a fallback service.

### Router behavior

The router supports both native passthrough and request/response conversion paths. Passthrough is conditional; do not assume every request body is opaque. Provider/adaptor selection can also be dynamic at runtime.

For the progressive user-action → End-to-End Flow → ICFG → Source view, use the [Runtime Atlas](https://burncloud.github.io/).

## Getting started

### Requirements

- A current stable Rust toolchain suitable for this workspace.
- Windows, Linux, or macOS. The desktop GUI path is Windows-specific in current `crates/interfaces/cli/src/main.rs`; non-Windows uses the server/LiveView path.

### Build

```bash
git clone https://github.com/burncloud/burncloud.git
cd burncloud
cp .env.example .env
cargo build
```

### Run

```bash
# Unified server path
cargo run -- server

# Current code routes `router` through the same run_async_server() path
cargo run -- router

# Desktop client on macOS and Windows; Linux prints server guidance
cargo run -- client

# Native desktop client on macOS and Windows; binds its local service before opening the window
cargo run
```

If the desktop service port is already in use, startup exits before opening the client window so it cannot silently attach to another process's service.

Current defaults in source:

| Setting | Default |
|---|---|
| `HOST` | `127.0.0.1` |
| `PORT` | `3000` |
| `BURNCLOUD_NODE_MODEL_SLOTS` | `2` slot upper limit; dynamically reduced by available memory (hard cap `3`) |
| `BURNCLOUD_LOCAL_ROUTE_MAX_CONCURRENCY` | `3` |

Other configuration is environment-driven; use `.env.example` and current source as the reference rather than copying values from old docs.

## Data-plane entry

`crates/traffic/router/src/lib.rs :: create_router_app` explicitly registers:

- `GET /v1/models`
- `GET /api/v1/usage`
- `GET /api/v1/usage/models`

Other unmatched data-plane requests enter `proxy_handler()` through the router fallback. For example, `POST /v1/chat/completions` reaches the data plane through this fallback rather than a dedicated Axum Chat handler registration.

A request requires valid runtime configuration such as credentials/tokens and usable upstream Channel configuration. Newly deployed local models choose their inference-slot count from current available memory and the verified model-file size, with a system-memory reserve and a two-slot default ceiling (hard cap `3`). The Router admits requests using the runtime's current `/slots` report. A full local model returns HTTP 503 with `error.code=local_model_busy` and a short retry interval; the desktop client retries within its existing bounded retry limit instead of queueing requests on the server.

## Development and tests

Initialize each source checkout once:

```bash
cargo run -- code init
```

`code init` installs local Git `pre-commit` and `commit-msg` hooks without starting the application or
creating runtime secrets. It checks for rustfmt, Clippy and cargo-deny, and installs
missing tools with `rustup component add` or `cargo install --locked cargo-deny`.
If an installation fails, existing hooks remain unchanged; rerun `code init` after
resolving the installation error. It is safe to repeat and also works from a checkout's
subdirectory or linked Git worktree. Windows requires Git for Windows (including
its bundled shell); the hook uses no PowerShell or Unix-only package manager.
Existing regular hooks are saved as `<hook>.burncloud-original` and run along with
the BurnCloud checks. Configured `core.hooksPath` and symlink hooks are left
untouched: integrate the managed sequence (cargo fmt, `cargo run -- code test --staged`,
cargo clippy, cargo deny) into that hook manager instead, or remove the custom setting
before initializing.

Run the same local automation yourself:

```bash
cargo run -- code test                         # select from local changes
cargo run -- code test --plan                  # explain selection without checking
cargo run -- code test --base origin/main      # include committed branch changes
cargo run -- code test --all                   # full workspace, even if clean
cargo run -- code test --last                  # latest result, counts and local log paths
```

`code test` uses Cargo's dependency graph to select changed packages and every
transitive workspace consumer, then runs only the affected Cargo tests with
`--no-default-features`. Root workspace/build configuration and unknown paths can
still force a full-workspace test, while `.github/**`, `clippy.toml` and `deny.toml`
do not expand the test scope. A package's own `Cargo.toml` follows that package's
dependency closure. A clean checkout or test-irrelevant change explicitly reports
that no tests ran; use `--all` to override.

The managed pre-commit hook runs `cargo fmt --all -- --check`, then
`code test --staged`, strict workspace Clippy, and `cargo deny check`. Stage or
stash tracked changes and non-ignored untracked files before committing: Cargo checks
the working tree, so partial staging is rejected. Missing tools and failed commands
block the commit.
Each run records a JSON summary and individual Cargo logs under the repository's
Git directory (`.git/burncloud/checks/`). The terminal shows ✅ or ❌ per check and
counts passed, failed and ignored tests by unit, integration and doc suite. On
successful commits, `commit-msg` appends `BurnCloud-Checks`, `BurnCloud-Fmt`,
`BurnCloud-Tests`, `BurnCloud-Clippy`, `BurnCloud-Deny` and the checked staged-tree
hash to the commit message. For documentation-only commits, fmt/Clippy/deny still report `PASS` while the test receipt reports `SKIP`, because no test-relevant package was selected. Full logs stay local; the compact receipt travels with the
commit. A changed index or HEAD after the checks blocks stamping.
External test prerequisites, ignored files, existing lint/advisory policies and
platform-specific CI still apply. This local command does not replace remote
branch protection or claim to run every CI script/feature combination.

The implementation and regression tests live in the independent Rust package
[`burncloud-code`](crates/platform/code/README.md). `cargo test -p burncloud-code`
checks initialization, selection and real Git commit blocking on Windows and Linux
without building application services; Cargo check execution is stubbed in those
regression tests. There is no Python or Shell test executor. The lightweight
`cargo run -p burncloud-code -- test` also works when application compilation blocks
the root command, using exactly the same Rust implementation.

Typical local checks include targeted package checks/tests plus the relevant integration/E2E flow. Provider/cloud tests may require environment credentials; do not treat unavailable external tests as a pass.

Repository-wide formatting/lint commands include:

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets
```

Root workspace Clippy configuration currently denies `unwrap_used`, warns on `expect_used`, and denies configured disallowed types.

## Contributing

Before changing code, inspect the real source path, preserve existing behavior, and run the relevant tests. Keep personal agent instructions and working documentation in ignored local `AGENTS.md` and `docs/` paths.

## License

MIT License © BurnCloud contributors

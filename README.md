# `mc-test`

Rust-orchestrated, multi-loader in-game test harness for Minecraft 26.x (**Fabric** & **NeoForge**, **Dedicated Server** & **Real Headless Client**, **Multi-Client**, **Restart Persistence**, and **Production Multi-Mod Stacks**).

## Key Design Principles

- **Single Git Repository:** Rust orchestrator (`crates/`) + zero-dependency Java multi-loader control agent (`agent/`).
- **Zero Mod Dependencies in `mc-test-agent`:** Uses only Minecraft's bundled Netty & Gson so it can test `Knot` itself as well as standalone mods and full mod stacks (`Knot`, `UILib`, `YAMLConfig`, `ArcLib`, `ItemRestrictions`, `Jobs+`, `GriefLogger`).
- **Non-Invasive:** Zero edits required in target mod repositories. `GradleDevLauncher` injects the agent via ephemeral `--init-script`; `ProductionLauncher` boots cached Fabric & NeoForge runtimes directly against built release jars without Gradle.
- **Deterministic & Fail-Fast:** Localhost WebSocket JSON-RPC 2.0 with bearer token auth, tick-barrier waits, Log4j2 error capture, `MixinEnvironment.audit()`, perceptual `dssim` visual regression diffing, and Unix process-group teardown.

## Quick Start

```bash
# 1. Verify local environment (Java 25, Gradle wrapper, Xvfb, Mesa Lavapipe/LLVMpipe)
cargo run -p mc-test-cli -- doctor

# 2. Build & cache Fabric and NeoForge mc-test-agent jars
cargo run -p mc-test-cli -- build-agent --mc 26.3

# 3. Tier-1 Mixin + boot audit (zero scenario required)
cargo run -p mc-test-cli -- audit /path/to/MyMod --loaders fabric,neoforge --sides server,client --headed

# 4. Scaffold mc-test/ in a mod repository
cargo run -p mc-test-cli -- init /path/to/MyMod

# 5. Run full YAML scenario suite with JUnit XML output
cargo run -p mc-test-cli -- run /path/to/MyMod --loaders fabric,neoforge --junit report.xml

# 6. Run against built release jars + dependency stack (zero Gradle)
cargo run -p mc-test-cli -- run /path/to/MyMod --mode production --junit report.xml
```

## MCP Server (`mc-test-mcp`)

`mc-test-mcp` exposes `mc_test_doctor`, `mc_test_audit`, `mc_test_run`, and `mc_test_read_artifacts` over stdio JSON-RPC so AI coding agents can run in-game tests and inspect captured logs & failure screenshots directly.

## Antigravity Skills

Workspace skills live in `.agents/skills/`:

- `mc-test-run` — run audits, E2E suites (`gradle_dev` & `production`), visual snapshot checks, and triage failure artifacts.
- `mc-test-author` — author deterministic YAML scenarios, visual snapshots, multi-client/restart/SQLite tests, and `McTestExtension` Java SPI hooks.
- `mc-test-dev` — extend `mc-test` (new JSON-RPC methods, `mc-mcp`-verified MC 26.x agent maintenance/porting).

To make these skills available globally across all your Minecraft mod repositories (`ArcLib`, `Knot`, `UILib`, `YAMLConfig`, `Jobs+`, `GriefLogger`, etc.):

```bash
./scripts/install-antigravity-skills.sh
```

## Documentation

- [Control Protocol Spec](docs/protocol.md)
- [YAML Scenarios & CI Guide](docs/scenarios.md)
- [`McTestExtension` Java SPI](docs/extensions.md)
- [Reference Ecosystem Scenarios](examples/)

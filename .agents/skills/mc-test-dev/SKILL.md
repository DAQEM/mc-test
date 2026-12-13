---
name: mc-test-dev
description: >-
  Develop, maintain, and upgrade the `mc-test` repository itself (Rust
  orchestrator crates, JSON-RPC 2.0 protocol, `mc-test-agent` Fabric/NeoForge
  Java mod, `GradleDevLauncher`, `ProductionLauncher`, and `mc-test-mcp`). Use
  this skill when modifying `mc-test` source code, adding new RPC methods, or
  porting `mc-test-agent` to a newer Minecraft 26.x release.
---

# Developing & Maintaining `mc-test`

## Non-Negotiable Architecture Rules

1. **Zero Third-Party Mod Dependencies in `agent/`:** `mc-test-agent` must depend ONLY on Minecraft + Fabric Loader / NeoForge + Mixin (`compileOnly`). Use Minecraft's bundled Netty and Gson so the agent jar needs no shaded libraries and can test `Knot` itself.
2. **Query `mc-mcp` Before Writing Any Minecraft/Loader Java Code:** Never guess Minecraft 26.x, Fabric, or NeoForge method signatures. Always verify with `mc-mcp` (`get_source`, `search_symbols`, `inspect_bytecode`, `validate_hooks`).
3. **Server/Client Classloading Isolation:** Keep all `net.minecraft.client.*` references strictly inside `com.daqem.mctest.client.*` and `com.daqem.mctest.mixin.client.*` (listed only under `"client": [...]` in `mctest-common.mixins.json`). Dedicated servers must never classload client classes.
4. **Main-Thread Marshaling:** Never mutate world, player, or GUI state on Netty I/O threads. Always dispatch via `server.execute(...)` or `Minecraft.getInstance().execute(...)` and resolve a `CompletableFuture<JsonElement>`.
5. **Isolate MC-Version-Specific APIs:** Put version-sensitive calls inside `agent/common/src/main/java/com/daqem/mctest/compat/McVersionAdapter.java`.
6. **Non-Invasive Launchers:** Neither `GradleDevLauncher` nor `ProductionLauncher` may write files into a target mod repository. Note that Fabric Loom resolves `runDir` relative to `project.projectDir` (so relativize sandbox paths and set `t.doFirst { t.workingDir = ... }`).

## Adding a New JSON-RPC Method

1. **Protocol (`crates/mc-test-protocol`):** Add typed params/result structs in `src/methods.rs` (and shared snapshots in `src/types.rs`) plus a round-trip unit test.
2. **Java Agent (`agent/common`):**
   - Verify exact MC 26.x APIs via `mc-mcp`.
   - Register the handler in `ServerRpcHandlers.java` or `ClientRpcHandlers.java` (marshaled onto the game thread).
   - Rebuild and cache both loader jars:
     ```bash
     cargo run -p mc-test-cli -- build-agent --mc 26.3
     ```
3. **Rust SDK / Scenarios:**
   - Expose convenience helpers in `crates/mc-test-core/src/rpc_client.rs` and `crates/mc-test-scenarios/src/harness.rs` if applicable.
   - Generic `server.*` / `client.<name>.*` YAML steps automatically dispatch through `runner.rs` without extra wiring unless special client-side processing (like screenshots or `connect`) is needed.
4. **Docs:** Document the method in `docs/protocol.md` and `.agents/skills/mc-test-author/references/dsl-cheatsheet.md`.

## Porting `mc-test-agent` to a Newer MC 26.x Release

Read [mc-26x-porting.md](./references/mc-26x-porting.md) before bumping `minecraft_version` in `agent/gradle.properties`.

## Verification Gates (Run Before Committing)

1. Zero-warning Rust tests:
   ```bash
   cargo test --workspace
   ```
2. Both Fabric and NeoForge agent jars build cleanly:
   ```bash
   (cd agent && ./gradlew build --no-daemon)
   cargo run -p mc-test-cli -- build-agent --mc 26.3
   ```
3. Live dual-loader verification against a real mod repo (without touching the target repo):
   ```bash
   cargo run -p mc-test-cli -- audit /path/to/ModRepo --loaders fabric,neoforge --sides server,client --headed
   cargo run -p mc-test-cli -- run /path/to/ModRepo --loaders fabric,neoforge --headed
   cargo run -p mc-test-cli -- run /path/to/ModRepo --mode production --loaders fabric,neoforge --headed
   ```

---
name: mc-test-run
description: >-
  Run and diagnose real in-game Minecraft 26.x tests across Fabric and NeoForge
  (server, client, multi-client, visual regression, and production mod stacks)
  using `mc-test` or `mc-test-mcp`. Use this skill when the user asks to audit
  mixins, run in-game mod tests, update visual snapshots, verify Fabric/NeoForge
  parity, or debug failing `mc-test` runs and artifacts.
---

# Running & Diagnosing `mc-test` Suites

Use `mc-test` (CLI) or `mc-test-mcp` (if registered as an MCP server) to boot real Minecraft 26.x server and client JVMs, audit Mixins, execute declarative YAML scenarios, and inspect failure artifacts without modifying target mod repositories.

## Step 1: Preflight Environment Check

Run doctor first when operating on a new machine or after updating `mc-test-agent`:

```bash
mc-test doctor --mc 26.3
```

- If `Cached Agent Jars` reports `missing`, build and cache them once:
  ```bash
  mc-test build-agent --mc 26.3
  ```
- If `Xvfb` is missing on a developer desktop with `DISPLAY` or `WAYLAND_DISPLAY` set, pass `--headed` to client commands. On headless CI/servers without a desktop display, install `xvfb`, `mesa-vulkan-drivers` (Lavapipe), and `libgl1-mesa-dri` / `mesa-dri-drivers` (LLVMpipe).

## Step 2: Choose the Right Verification Tier

### Tier 1 — Fast Boot + Mixin Audit (No Scenario Required)
Use after porting, refactoring mixins, or changing dependencies:

```bash
mc-test audit /path/to/ModRepo --loaders fabric,neoforge --sides server,client
```
(Add `--headed` if `Xvfb` is unavailable locally.)

### Tier 2 — Declarative YAML E2E Suite (`gradle_dev` Mode)
Fast iteration against a mod repo's Gradle subprojects (`:testmod-fabric` / `:testmod-neoforge`, falling back to `:fabric` / `:neoforge`):

```bash
mc-test run /path/to/ModRepo \
  --loaders fabric,neoforge \
  --junit mc-test-results/junit.xml \
  --output-dir mc-test-results
```

- Run an external suite without modifying the target repo: `--suite /path/to/suite`
- Run a single case or scenario glob: `--filter "*action_screen*"`
- Refresh golden visual baselines intentionally: `mc-test update-snapshots /path/to/ModRepo`

### Tier 3 — Production Release Jar & Multi-Mod Stack Verification
Tests built release jars (`<loader>/build/libs/*.jar`) + `extra_mods` / `loader_extra_mods` with zero Gradle overhead, catching packaging, `fabric.mod.json`/`neoforge.mods.toml`, AT/AW, and Mixin bundling issues:

```bash
mc-test run /path/to/ModRepo --mode production --loaders fabric,neoforge
```

Ensure target mod jars are built first (`./gradlew build` in the target repo).

## Step 3: Using `mc-test-mcp` (When Available)

Prefer the structured MCP tools over shelling out when `mc-test-mcp` is connected:
1. `mc_test_doctor` — verify JDK 25, display/GPU, and cached agent jars.
2. `mc_test_audit` — run Tier-1 mixin + boot audit and inspect `loaded_mods` / `mixin_error` / `unexpected_errors`.
3. `mc_test_run` — run filtered or full scenarios; inspect returned `passed`, `failure_reason`, `unexpected_errors`, and absolute `screenshots` / `artifact_dir` paths.
4. `mc_test_read_artifacts` — read `report.json`, tail logs, `captured_errors.json`, `last_screen.json`, and visual diff PNG paths from `output_dir`.

## Step 4: Triaging Failures

When a run fails, inspect artifacts in this order instead of guessing:
1. Read `<output_dir>/report.json` for the exact failing step, loader, and `failure_reason`.
2. Check `<output_dir>/artifacts/<loader>/<scenario>/<case>/captured_errors.json` for Log4j2 `ERROR`/`FATAL` stacktraces caught during the case.
3. Check `<output_dir>/artifacts/<loader>/<scenario>/<case>/logs/server.log` and `client-<name>.log`.
4. For UI or visual failures:
   - Read `last_screen.json` (open screen class, title, widget bounds/visibility).
   - View `<output_dir>/diffs/<loader>/<scenario>/<name>.diff.png` (changed pixels glow bright magenta) and `failure-<client>.png`.

For common MC 26.3 runtime issues (RenderPearl fallback, offline whitelist, visual background drift, Loom `runDir`), see [troubleshooting.md](./references/troubleshooting.md).

## Validation

Confirm the run succeeded cleanly:
- Exit code `0` and `failed_cases: 0` in `report.json` (and `failures="0"` in JUnit XML if enabled).
- Target mod repo remains clean (`git -C <repo> status --short` shows no stray files).
- No leftover Minecraft JVMs remain (`pgrep -af mc.test.rpc.port` returns nothing).

---
name: mc-test-author
description: >-
  Author declarative YAML in-game test suites, visual regression snapshots,
  multi-client and restart-persistence scenarios, and optional Java
  `McTestExtension` SPI hooks for `mc-test`. Use this skill when the user asks
  to add or expand in-game tests for a Minecraft 26.x mod (Knot, UILib,
  YAMLConfig, ArcLib, ItemRestrictions, Jobs+, GriefLogger, or standalone mods).
---

# Authoring `mc-test` Scenarios & Mod Extensions

Follow this workflow to write reliable, deterministic Fabric + NeoForge test suites that pass identically in `gradle_dev` and `production` modes.

## Step 1: Scaffold Suite Configuration

Initialize `<repo>/mc-test/` (or create an external suite directory passed via `--suite`):

```bash
mc-test init /path/to/ModRepo
```

Configure `mc-test/config.yaml`:
- Set `mod_id`, `mc_version: "26.3"`, and `loaders: [fabric, neoforge]`.
- Keep `launcher.mode: gradle_dev` for fast dev iteration, and declare `launcher.loader_extra_mods` (Maven coords or local jar paths) so `--mode production` works out of the box too.
- Keep `error_policy.fail_on_log_error: true`; only add narrow `ignore_patterns` if a negative test intentionally triggers an error log.

## Step 2: Structure Scenarios for Determinism & Isolation

Every scenario file lives in `<suite>/scenarios/<name>.yaml` with `name`, `topology`, `setup`, `cases`, and optional `teardown`.

### Mandatory Best Practices
1. **Audit mixins in `setup:`** before running feature assertions:
   ```yaml
   setup:
     - server.audit_mixins: {}
     - client.alice.audit_mixins: {}
     - client.alice.connect: {}
     - server.run_command: { command: "op alice" }
     - server.world.fill: { from: [-8, 3, -8], to: [8, 3, 8], block: "minecraft:stone" }
     - server.wait_ticks: { ticks: 10 }
   ```
2. **Never rely on wall-clock sleeps.** Use `wait_until` with `timeout_ticks` + `interval_ticks` to wait for S2C packets, screens, inventory updates, or entity spawns.
3. **Keep every case self-contained** so `--filter <case_name>` passes standalone:
   - Place shared arena geometry in `setup:`.
   - Reset player state (`server.player.clear_inventory`, `server.player.set_gamemode`, `server.player.teleport`) at the start of state-mutating cases.
   - Beware MC 26.3 flat world ground height (`Y = -60`); build a floor platform at `Y = 3` and teleport players to `Y = 4.0`.
4. **Always use key names, never raw scancodes:** pass `"key.keyboard.right"`, `"key.keyboard.escape"`, `"key.keyboard.e"` (resolved via `InputConstants.getKey`). Mouse buttons are `"left"`, `"middle"`, `"right"` (mapped internally to SDL3 `1`/`2`/`3`).
5. **Verify BOTH sides for sync bugs:** after triggering an action, query `server.player.query` AND `client.<name>.player.query` to catch inventory/velocity/block desyncs.

## Step 3: Writing Deterministic Visual Regression Cases

1. Place visual snapshot cases **before** cases that trigger vanilla recipe-unlock toasts.
2. Freeze world visuals before opening the screen:
   - `server.player.clear_inventory`
   - `server.world.set_time: { time: 6000 }`
   - `server.world.set_weather: { weather: "clear" }`
   - `server.player.teleport` to `[0.5, 4.0, 0.5]` with `pitch: 90.0` + `client.<name>.input.look: { yaw: 0.0, pitch: 90.0 }` (looking straight down at the 17×17 stone platform).
3. Pass explicit deterministic arguments to commands (e.g., `/arc screen action test:feather_on_jump` rather than relying on `HashMap` order).
4. Combine golden baseline check (`snapshot: true, max_dssim: 0.02`) with interaction diff (`must_differ_from: "<earlier_shot>"`).

## Step 4: Persistence, Multi-Client, Filesystem & SQLite Patterns

- **Multi-client:** set `topology.clients: [alice, bob]`. Each client receives a distinct `--username` and offline UUID automatically.
- **Restart persistence:** call `server.restart: {}` (preserves world, `config/`, and SQLite DBs in the sandbox). Disconnect & reconnect clients afterward.
- **Config files (`YAMLConfig`):** use `fs.assert_exists`, `fs.read`, and `fs.write` with `scope: server | client.<name> | sandbox`.
- **SQLite (`GriefLogger`):** use `sqlite.query { db, sql, scope: server, save_as }` and assert `rows[0].<col>` or `row_count`.

## Step 5: Optional `McTestExtension` Java SPI (`ext.<ns>.*`)

Only add a Java extension when generic `server.*` / `client.*` / `fs.*` / `sqlite.query` steps cannot observe internal mod state (e.g., `ext.knot.event_counts`, `ext.uilib.component_tree`):
1. Add `mc-test-agent-common` as `compileOnly` in the mod's `testmod-common` subproject.
2. Implement `com.daqem.mctest.api.McTestExtension` and register it in `META-INF/services/com.daqem.mctest.api.McTestExtension`.
3. **Thread safety:** always dispatch game/UI reads/writes through `server.execute(...)` or `Minecraft.getInstance().execute(...)` and resolve a `CompletableFuture<JsonElement>`.

For full RPC method signatures, expression syntax, and extension code templates, read [dsl-cheatsheet.md](./references/dsl-cheatsheet.md).

## Step 6: Validate Both Loaders

1. If the scenario uses `snapshot: true`, generate golden baselines first:
   ```bash
   mc-test update-snapshots /path/to/ModRepo --loaders fabric,neoforge
   ```
2. Run the full suite AND test a standalone `--filter` case to prove isolation:
   ```bash
   mc-test run /path/to/ModRepo --loaders fabric,neoforge
   mc-test run /path/to/ModRepo --loaders fabric --filter "<visual_or_key_case>"
   ```

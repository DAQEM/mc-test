# Declarative YAML Scenarios & CI Guide

## Suite Layout

By default `mc-test run <repo>` loads `<repo>/mc-test/` (or pass `--suite <dir>` to keep scenarios external):

```text
<repo>/mc-test/
├── config.yaml
├── scenarios/
│   └── my_feature.yaml
└── snapshots/
    ├── fabric/
    │   └── my_screen.png
    └── neoforge/
        └── my_screen.png
```

## `config.yaml`

```yaml
mod_id: arc
mc_version: "26.3"
loaders: [fabric, neoforge]
launcher:
  mode: gradle_dev            # or "production"
  fabric_project: ":testmod-fabric"
  neoforge_project: ":testmod-neoforge"
  backend: auto               # auto | opengl | vulkan
  extra_mods: []              # shared local jars or Maven coords
  loader_extra_mods:
    fabric:
      - "net.fabricmc.fabric-api:fabric-api:0.169.0+26.3"
      - "com.daqem.knot:knot-fabric:22.2.10"
    neoforge:
      - "com.daqem.knot:knot-neoforge:22.2.10"
error_policy:
  fail_on_log_error: true
  ignore_patterns: []
```

## Step Primitives

- **Server & Client RPCs:** `server.<method>`, `client.<name>.<method>`, `ext.<ns>.<method>` (with `actor: server | client.<name>`). Add `save_as: var_name` to bind the JSON response into the expression context.
- **Restart Persistence:** `server.restart: {}` cleanly shuts down the server, keeps world/configs/SQLite DBs intact in the sandbox, and boots a fresh server JVM on the same port.
- **Deterministic Polling:**
  ```yaml
  - wait_until:
      timeout_ticks: 40
      interval_ticks: 2
      actor: server
      call:
        server.player.query: { name: alice, save_as: p }
      expr: "p.inventory contains 'minecraft:feather'"
  ```
- **Assertions & Expressions:** `assert: { expr: "...", message?: "..." }` supports field paths (`a.b[0].c`), `.len`, `len(x)`, `abs(x)`, arithmetic, comparisons, `&&`, `||`, `!`, `contains`, `starts_with`, `ends_with`, `matches` (regex), and `${var.path}` string interpolation.
- **Filesystem Helpers:** `fs.write`, `fs.read`, `fs.assert_exists` (`scope: server | sandbox | client.<name>`).
- **SQLite Queries:** `sqlite.query { db, sql, scope?, save_as }` returns `{ row_count, rows: [...] }`.
- **Visual Regression:**
  ```yaml
  - client.alice.screenshot: { name: "screen_p1", snapshot: true, max_dssim: 0.015 }
  - client.alice.input.key: { key: "key.keyboard.right", action: "tap" }
  - client.alice.screenshot: { name: "screen_p2", must_differ_from: "screen_p1" }
  ```

## GitHub Actions CI Example

```yaml
name: In-Game Tests (mc-test)
on: [push, pull_request]

jobs:
  mc-test:
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@v4
      - uses: actions/setup-java@v4
        with:
          distribution: temurin
          java-version: 25

      - name: Install headless rendering dependencies (Xvfb + Mesa Lavapipe/LLVMpipe)
        run: |
          sudo apt-get update
          sudo apt-get install -y xvfb mesa-vulkan-drivers libgl1-mesa-dri

      - name: Run mc-test suite
        run: |
          mc-test run . \
            --loaders fabric,neoforge \
            --junit mc-test-results/junit.xml \
            --output-dir mc-test-results

      - name: Publish JUnit Test Report
        if: always()
        uses: EnricoMi/publish-unit-test-result-action@v2
        with:
          files: mc-test-results/junit.xml

      - name: Upload Failure Screenshots & Logs
        if: failure()
        uses: actions/upload-artifact@v4
        with:
          name: mc-test-artifacts
          path: mc-test-results/
```

# `mc-test` Troubleshooting Reference

## Common Issues & Fixes

### 1. Visual Regression Fails Only on One Loader or Under `--filter`
- **Symptom:** `dssim > max_dssim`, and `*.diff.png` shows magenta pixels outside the GUI panel or in the top-right corner.
- **Root Cause:** Translucent screens render over the live 3D world (drifting clouds, mobs, world horizon edge) or transient vanilla toasts (`New Recipe(s) Unlocked!`) left over from an earlier case.
- **Fix:**
  - Put a large uniform floor in `setup:` (e.g., `server.world.fill: { from: [-8, 3, -8], to: [8, 3, 8], block: "minecraft:stone" }`).
  - Before capturing a golden screenshot: freeze time (`server.world.set_time: { time: 6000 }`), set weather clear (`server.world.set_weather: { weather: "clear" }`), teleport the player to `[0.5, 4.0, 0.5]` looking straight down (`pitch: 90.0`), and clear inventory.
  - Run visual snapshot cases before cases that grant items/unlock recipes, or pass an explicit deterministic target to commands (avoid relying on `HashMap` iteration order).

### 2. Client Fails to Connect (`You are not white-listed on this server!`)
- **Cause:** MC 26.3 defaults whitelist on when `online-mode=false` unless explicitly disabled.
- **Fix:** `mc-test`'s `Sandbox` automatically sets `white-list=false` and `enforce-whitelist=false`. If using custom `server_properties` or pre-seeded world fixtures, ensure those keys are not overridden to `true`.

### 3. `Failed to create backend OpenGL` / Offline Auth Errors on Client Boot
- **Cause:** MC 26.3's RenderPearl may probe OpenGL before falling back to Vulkan, and dev/offline clients cannot contact Mojang Realms/Yggdrasil.
- **Fix:** `mc-test` ignores these benign startup messages by default. If a mod logs an expected error during a negative test case, add a narrow regex under `error_policy.ignore_patterns` in `config.yaml`.

### 4. Headless Client Fails on Linux CI
- **Symptom:** `Xvfb is not installed` or GPU initialization crash.
- **Fix:**
  - Debian/Ubuntu: `sudo apt-get install -y xvfb mesa-vulkan-drivers libgl1-mesa-dri`
  - Fedora: `sudo dnf install xorg-x11-server-Xvfb mesa-vulkan-drivers mesa-dri-drivers`
  - Force a specific RenderPearl software backend in `config.yaml` via `launcher.backend: vulkan` (Lavapipe) or `launcher.backend: opengl` (LLVMpipe).

### 5. `ProductionLauncher` Missing Mod Dependencies
- **Symptom:** ModLoader complains about missing required mod (`knot`, `uilib`, `yamlconfig`, `fabric-api`).
- **Fix:** Add Maven coordinates (`group:artifact:version`) or local jar paths under `launcher.extra_mods` (shared) or `launcher.loader_extra_mods.fabric` / `launcher.loader_extra_mods.neoforge` in `config.yaml`. `ProductionLauncher` automatically checks `~/.cache/mc-test/mods`, `~/.m2/repository`, `~/.gradle/caches/modules-2/files-2.1`, DAQEM Maven, Fabric Maven, NeoForge Maven, Modrinth Maven, and Maven Central.

### 6. Target Repo `./gradlew` Missing Executable Bit
- `mc-test` invokes `sh <repo>/gradlew`, so target repositories checked out without `+x` on `gradlew` work without modifying the repository.

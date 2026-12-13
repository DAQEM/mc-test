# Minecraft 26.x Porting Reference for `mc-test-agent`

## Verified MC 26.3 API Facts (Check via `mc-mcp` on Each Bump)

- **Java:** JDK 25 (`compatibilityLevel: JAVA_25`, unobfuscated MC 26.x; Fabric Loom 1.15.5 uses `implementation` rather than `modImplementation`).
- **Identifiers:** `net.minecraft.resources.Identifier` (`Identifier.parse(String)`), not `ResourceLocation`.
- **Time & Weather:**
  - Weather: `MinecraftServer.setWeatherParameters(clearTime, rainTime, raining, thundering)`.
  - Time: `ServerClockManager` via `server.clockManager().setTotalTicks(clock, ticks)` using `level.dimensionTypeRegistration().value().defaultClock()`.
- **NBT Serialization:** `TagValueOutput.createWithContext(reporter, registries)` + `entity.saveWithoutId(output)` and `TagValueInput.create(reporter, registries, tag)` + `entity.load(input)`.
- **Item Components:** `DataComponentPatch.CODEC` with `registries.createSerializationContext(JsonOps.INSTANCE)`.
- **Equipment/Inventory:** Armor slots live on `LivingEntity` via `EquipmentSlot.FEET/LEGS/CHEST/HEAD` + `OFFHAND`; main 36 slots via `Inventory.getNonEquipmentItems()`.
- **GameTest Runner:** `GameTestBatchFactory.divideIntoBatches(...)` and `GameTestRunner.Builder.fromBatches(batches, server).build()` (takes `MinecraftServer`, not `ServerLevel`).
- **Client Screen & RenderTarget:**
  - Current screen: `minecraft.gui.screen()` and `minecraft.gui.setScreen(screen)`.
  - Main framebuffer: `minecraft.gameRenderer.mainRenderTarget()` passed to `Screenshot.takeScreenshot(target, downscale, consumer)`.
- **Client SDL3 Input:**
  - `KeyboardHandler.keyPress(handle, action, new KeyEvent(scancode, keycode, modifiers))`
  - `KeyboardHandler.charTyped(handle, new CharacterEvent(codepoint))`
  - `MouseHandler.onButton(handle, new MouseButtonInfo(sdlButton, modifiers), action)` where SDL buttons are `1 = left`, `2 = middle`, `3 = right`.
  - `MouseHandler.onMove(handle, rawX, rawY, 0, 0)` and `MouseHandler.onScroll(handle, dx, dy)`.
  - Resolve key names via `InputConstants.getKey(String)`.

## Upgrade Checklist (e.g., 26.3 → 26.4)

1. Update `minecraft_version`, `neo_form_version`, `fabric_loader_version`, `fabric_version`, and `neoforge_version` in `agent/gradle.properties`, plus `McVersionAdapter.MC_VERSION`.
2. Query `mc-mcp` for the target MC version to check any changed signatures in `McVersionAdapter`, `ServerRpcHandlers`, `ClientRpcHandlers`, `ClientInputDriver`, and the 5 mixins (`MinecraftServerMixin`, `PlayerListMixin`, `MinecraftClientMixin`, `GuiMixin`, `ChatComponentMixin`).
3. Run `(cd agent && ./gradlew build --no-daemon)` and `mc-test build-agent --mc <new_version>`.
4. Verify `mc-test audit` (both loaders, both sides) and `mc-test run` (both `gradle_dev` and `production` modes).

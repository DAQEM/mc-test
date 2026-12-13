# `mc-test` Control Protocol Specification (v1.0)

`mc-test` controls real Minecraft 26.x server and client JVMs from Rust over a localhost WebSocket JSON-RPC 2.0 connection. Neither Rust nor `mc-test-agent` re-implements Minecraft's wire protocol; all game-state mutations, input injection, and screenshots execute inside the real game JVM on the main game/render thread.

## Transport & Authentication

- **Endpoint:** `ws://127.0.0.1:<port>/rpc` (bound strictly to loopback `127.0.0.1`)
- **Configuration JVM Properties:**
  - `-Dmc.test.rpc.port=<port>` (agent stays completely dormant if unset)
  - `-Dmc.test.rpc.token=<64-char-hex-token>`
  - `-Dmc.test.role=server|client`
- **Authentication:** `Authorization: Bearer <token>` HTTP header (or `?token=<token>` query parameter) validated in constant time during the WebSocket HTTP upgrade handshake. Invalid tokens receive `HTTP 401 Unauthorized`.
- **Readiness Signal:** Once the Netty WebSocket server binds after world/title-screen initialization completes, `mc-test-agent` emits a single machine-parseable line on stdout:

```text
[MC_TEST_READY] {"role":"server","port":54321,"loader":"fabric","mc_version":"26.3"}
```

## Framing

Standard JSON-RPC 2.0 text WebSocket frames:

- **Request:** `{"jsonrpc":"2.0","id":1,"method":"server.wait_ticks","params":{"ticks":5}}`
- **Response:** `{"jsonrpc":"2.0","id":1,"result":{"current_tick":12}}`
- **Error:** `{"jsonrpc":"2.0","id":1,"error":{"code":-32010,"message":"...","data":{"exception":"...","stacktrace":"..."}}}`
- **Push Notification (no `id`):** `{"jsonrpc":"2.0","method":"event.screen_changed","params":{"class_name":"...","title":"..."}}`

### Push Events

| Method | Payload |
|---|---|
| `event.log_error` | `{level, logger, message, throwable?, thread?, timestamp_ms?}` |
| `event.uncaught_exception` | `{thread, message, stacktrace}` |
| `event.chat` | `{text, raw_json?}` |
| `event.screen_changed` | `{class_name?, title?}` |
| `event.player_joined` | `{name, uuid}` |
| `event.player_left` | `{name, uuid}` |

## RPC Methods

### `system.*` (Server & Client)

- `system.hello {}` → `{role, loader, mc_version, mods: [{id, version}], extensions: [string]}`
- `system.audit_mixins {}` → `{ok: bool, error?: string}`
- `system.drain_errors {clear?: bool}` → `{errors: [...]}`
- `system.shutdown {}` → `{ok: true}`

### `server.*`

- `server.wait_ticks {ticks}` → `{current_tick}`
- `server.run_command {command, as_player?}` → `{success, result, output: [string]}`
- `server.world.set_block {pos: [x,y,z], block, properties?, dimension?}` → `{ok: true}`
- `server.world.get_block {pos: [x,y,z], dimension?}` → `{block, properties, nbt?}`
- `server.world.fill` / `server.world.clear_area {from, to, block?, dimension?}` → `{ok: true}`
- `server.world.set_weather {weather: "clear"|"rain"|"thunder", duration?}` → `{ok: true}`
- `server.world.set_time {time, dimension?}` → `{ok: true}`
- `server.world.spawn_entity {entity, pos, nbt?, dimension?}` → `{uuid}`
- `server.world.query_entities {center, radius, entity_type?, dimension?}` → `{entities: [...]}`
- `server.player.query {name}` → `{name, uuid, pos, velocity, yaw, pitch, health, food, xp_level, xp_total, gamemode, dimension, inventory, armor, effects, advancements}`
- `server.player.give {name, item, count?, components?}` → `{ok: true}`
- `server.player.clear_inventory {name}` → `{ok: true}`
- `server.player.teleport {name, pos, yaw?, pitch?, dimension?}` → `{ok: true}`
- `server.player.set_gamemode {name, mode}` → `{ok: true}`
- `server.container.query {pos, dimension?}` → `{slots: [...]}`
- `server.datapack.reload {}` → `{ok, errors: [string]}`
- `server.gametest.run {selector?}` → `{passed, failed, cases: [...]}`

### `client.*` (Minecraft 26.3 SDL3 + RenderPearl)

- `client.connect {host, port, username?, timeout_ms?}` → `{connected: true, player_uuid}`
- `client.disconnect {}` → `{ok: true}`
- `client.create_singleplayer {name, flat?, gamemode?}` → `{ok: true}`
- `client.wait_ticks {ticks}` → `{client_tick}`
- `client.chat.send {message}` → `{ok: true}`
- `client.input.key {key, action: "press"|"release"|"tap", modifiers?, hold_ticks?}` → `{ok: true}` (resolves via `InputConstants.getKey(key)`)
- `client.input.char {text}` → `{ok: true}`
- `client.input.mouse_move {x, y, scaled?}` → `{ok: true}`
- `client.input.mouse_button {button: "left"|"middle"|"right", action: "press"|"release"|"click", x?, y?}` → `{ok: true}` (mapped to SDL 1/2/3)
- `client.input.scroll {delta_x?, delta_y, x?, y?}` → `{ok: true}`
- `client.input.move {forward?, back?, left?, right?, jump?, sprint?, sneak?, ticks}` → `{end_pos: [x,y,z]}`
- `client.input.look {yaw, pitch}` → `{ok: true}`
- `client.input.attack` / `client.input.use_item {hold_ticks?}` → `{ok: true}`
- `client.screen.inspect {}` → `{open, class_name?, title?, width?, height?, widgets: [...]}`
- `client.screen.click_widget {text?, index?, class_name?}` → `{clicked: true, x, y}`
- `client.screen.close {}` → `{ok: true}`
- `client.window.resize {width, height}` → `{gui_width, gui_height}`
- `client.i18n.get {key, args?}` → `{value}`
- `client.screenshot {path, downscale?}` → `{path, width, height}`
- `client.player.query {}` → `{name, uuid, pos, velocity, yaw, pitch, health, dimension, screen_class?, inventory}`

### `ext.*`

Extension RPCs exposed via `McTestExtension` are registered under `ext.<namespace>.<method>`. See [extensions.md](extensions.md).

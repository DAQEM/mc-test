# `mc-test` YAML DSL & SPI Cheatsheet

## Step Actions Quick Reference

### Server Steps (`server.*`)
- `server.hello: { save_as }` → `{ role, loader, mc_version, mods, extensions }`
- `server.audit_mixins: {}`
- `server.wait_ticks: { ticks }`
- `server.restart: {}`
- `server.run_command: { command, as_player?, save_as? }` → `{ success, result, output }`
- `server.world.set_block: { pos: [x,y,z], block, properties?, dimension? }`
- `server.world.get_block: { pos: [x,y,z], dimension?, save_as }` → `{ block, properties, nbt? }`
- `server.world.fill` / `server.world.clear_area`: `{ from: [x,y,z], to: [x,y,z], block?, dimension? }`
- `server.world.set_weather: { weather: "clear"|"rain"|"thunder", duration? }`
- `server.world.set_time: { time, dimension? }`
- `server.world.spawn_entity: { entity, pos: [x,y,z], nbt?, dimension?, save_as? }` → `{ uuid }`
- `server.world.query_entities: { center: [x,y,z], radius, entity_type?, dimension?, save_as }` → `{ entities }`
- `server.player.query: { name, save_as }` → `{ name, uuid, pos, velocity, yaw, pitch, health, food, xp_level, xp_total, gamemode, dimension, inventory, armor, effects, advancements }`
- `server.player.give: { name, item, count?, components? }`
- `server.player.clear_inventory: { name }`
- `server.player.teleport: { name, pos: [x,y,z], yaw?, pitch?, dimension? }`
- `server.player.set_gamemode: { name, mode }`
- `server.container.query: { pos: [x,y,z], dimension?, save_as }` → `{ slots }`
- `server.datapack.reload: { save_as? }` → `{ ok, errors }`
- `server.gametest.run: { selector?, save_as? }` → `{ passed, failed, cases }`

### Client Steps (`client.<name>.*`)
- `client.<n>.hello` / `audit_mixins` / `wait_ticks: { ticks }`
- `client.<n>.connect: { host?, port?, timeout_ms? }` (`host`/`port` default to cluster server)
- `client.<n>.disconnect: {}`
- `client.<n>.create_singleplayer: { name, flat?, gamemode? }`
- `client.<n>.chat.send: { message }`
- `client.<n>.input.key: { key: "key.keyboard.right", action: "press"|"release"|"tap", modifiers?, hold_ticks? }`
- `client.<n>.input.char: { text }`
- `client.<n>.input.mouse_move: { x, y, scaled? }`
- `client.<n>.input.mouse_button: { button: "left"|"middle"|"right", action: "press"|"release"|"click", x?, y? }`
- `client.<n>.input.scroll: { delta_x?, delta_y, x?, y? }`
- `client.<n>.input.move: { forward?, back?, left?, right?, jump?, sprint?, sneak?, ticks }` → `{ end_pos }`
- `client.<n>.input.look: { yaw, pitch }`
- `client.<n>.input.attack` / `use_item`: `{ hold_ticks? }`
- `client.<n>.screen.inspect: { save_as }` → `{ open, class_name?, title?, width?, height?, widgets }`
- `client.<n>.screen.click_widget: { text?, index?, class_name? }`
- `client.<n>.screen.close: {}`
- `client.<n>.window.resize: { width, height, save_as? }` → `{ gui_width, gui_height }`
- `client.<n>.i18n.get: { key, args?, save_as }` → `{ value }`
- `client.<n>.screenshot: { name, downscale?, snapshot?, max_dssim?, must_differ_from?, min_dssim? }`
- `client.<n>.player.query: { save_as }` → `{ name, uuid, pos, velocity, yaw, pitch, health, dimension, screen_class?, inventory }`

### Control, Filesystem, SQLite & Extensions
- `assert: { expr, message? }`
- `wait_until: { timeout_ticks, interval_ticks, actor: "server"|"client.<n>", call: { <step> }, expr }`
- `fs.write: { path, content, scope? }` / `fs.read: { path, scope?, save_as }` / `fs.assert_exists: { path, scope?, exists? }`
- `sqlite.query: { db, sql, scope?, save_as }` → `{ row_count, rows }`
- `ext.<ns>.<method>: { actor: "server"|"client.<n>", save_as?, ...params }`

## Expression Syntax

- Paths & indexing: `after.pos[1]`, `screen.widgets[0].message`, `srv_player.inventory.len`
- Functions: `len(x)`, `abs(x)`, `contains(haystack, needle)`, `str(x)`
- Operators: `||`, `&&`, `!`, `==`, `!=`, `<`, `<=`, `>`, `>=`, `+`, `-`, `*`, `/`, `contains`, `starts_with`, `ends_with`, `matches`
- String interpolation in step params: `"${var.field}"` (exact `"${var.num}"` preserves numeric/JSON type).

## `McTestExtension` Template

```java
public class MyModTestExtension implements McTestExtension {
    @Override
    public String namespace() {
        return "mymod";
    }

    @Override
    public void registerServerMethods(RpcRegistry registry) {
        registry.register("state", params -> {
            CompletableFuture<JsonElement> f = new CompletableFuture<>();
            // Always marshal onto server/client thread before touching game state!
            return f;
        });
    }
}
```
Register in `src/main/resources/META-INF/services/com.daqem.mctest.api.McTestExtension`.

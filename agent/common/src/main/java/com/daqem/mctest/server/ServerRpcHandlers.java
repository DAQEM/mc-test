package com.daqem.mctest.server;

import com.daqem.mctest.compat.McVersionAdapter;
import com.daqem.mctest.rpc.RpcDispatcher;
import com.daqem.mctest.rpc.RpcError;
import com.daqem.mctest.rpc.TickScheduler;
import com.google.gson.JsonArray;
import com.google.gson.JsonElement;
import com.google.gson.JsonObject;
import com.mojang.brigadier.exceptions.CommandSyntaxException;
import net.minecraft.commands.CommandSource;
import net.minecraft.commands.CommandSourceStack;
import net.minecraft.core.BlockPos;
import net.minecraft.core.Holder;
import net.minecraft.core.registries.BuiltInRegistries;
import net.minecraft.core.registries.Registries;
import net.minecraft.gametest.framework.GameTestBatch;
import net.minecraft.gametest.framework.GameTestBatchFactory;
import net.minecraft.gametest.framework.GameTestInfo;
import net.minecraft.gametest.framework.GameTestInstance;
import net.minecraft.gametest.framework.GameTestRunner;
import net.minecraft.gametest.framework.MultipleTestTracker;
import net.minecraft.network.chat.Component;
import net.minecraft.resources.Identifier;
import net.minecraft.server.MinecraftServer;
import net.minecraft.server.level.ServerLevel;
import net.minecraft.server.level.ServerPlayer;
import net.minecraft.world.Container;
import net.minecraft.world.entity.Entity;
import net.minecraft.world.entity.EntitySpawnReason;
import net.minecraft.world.entity.EntityType;
import net.minecraft.world.entity.EquipmentSlot;
import net.minecraft.world.item.Item;
import net.minecraft.world.item.ItemStack;
import net.minecraft.world.level.GameType;
import net.minecraft.world.level.block.Block;
import net.minecraft.world.level.block.Blocks;
import net.minecraft.world.level.block.entity.BlockEntity;
import net.minecraft.world.level.block.state.BlockState;
import net.minecraft.world.level.block.state.properties.Property;
import net.minecraft.world.phys.AABB;

import java.util.ArrayList;
import java.util.Collection;
import java.util.List;
import java.util.Map;
import java.util.Optional;
import java.util.concurrent.CompletableFuture;
import java.util.concurrent.atomic.AtomicBoolean;
import java.util.concurrent.atomic.AtomicInteger;
import java.util.function.Supplier;

/**
 * Registers all {@code server.*} JSON-RPC methods, marshaling every game-state
 * read/write onto the Minecraft server thread via {@code server.execute(...)}.
 */
public final class ServerRpcHandlers {
    private ServerRpcHandlers() {}

    public static void register(RpcDispatcher dispatcher, MinecraftServer server, TickScheduler ticks) {
        dispatcher.register("server.wait_ticks", params -> {
            int count = params.has("ticks") ? params.get("ticks").getAsInt() : 1;
            return ticks.waitTicks(count).thenApply(tick -> {
                JsonObject res = new JsonObject();
                res.addProperty("current_tick", tick);
                return res;
            });
        });

        dispatcher.register("server.run_command", params -> onServer(server, () -> {
            String raw = requireString(params, "command").trim();
            String command = raw.startsWith("/") ? raw.substring(1) : raw;
            List<String> output = new ArrayList<>();
            CommandSource capturing = new CommandSource() {
                @Override
                public void sendSystemMessage(Component message) {
                    output.add(message.getString());
                }

                @Override
                public boolean acceptsSuccess() {
                    return true;
                }

                @Override
                public boolean acceptsFailure() {
                    return true;
                }

                @Override
                public boolean shouldInformAdmins() {
                    return false;
                }
            };

            CommandSourceStack base;
            if (params.has("as_player") && !params.get("as_player").isJsonNull()) {
                ServerPlayer player = requirePlayer(server, params.get("as_player").getAsString());
                base = player.createCommandSourceStack();
            } else {
                base = server.createCommandSourceStack();
            }
            AtomicBoolean succeeded = new AtomicBoolean(false);
            AtomicInteger resultCode = new AtomicInteger(0);
            CommandSourceStack source = base.withSource(capturing).withCallback((ok, value) -> {
                succeeded.set(ok);
                resultCode.set(value);
            });

            server.getCommands().performPrefixedCommand(source, command);

            JsonObject res = new JsonObject();
            res.addProperty("success", succeeded.get());
            res.addProperty("result", resultCode.get());
            JsonArray outArr = new JsonArray();
            for (String line : output) {
                outArr.add(line);
            }
            res.add("output", outArr);
            return res;
        }));

        dispatcher.register("server.world.set_block", params -> onServer(server, () -> {
            ServerLevel level = McVersionAdapter.resolveLevel(server, optString(params, "dimension"));
            BlockPos pos = requireBlockPos(params, "pos");
            String blockName = requireString(params, "block");
            Block block = BuiltInRegistries.BLOCK.getOptional(McVersionAdapter.parseId(blockName))
                    .orElseThrow(() -> new RpcError(RpcError.INVALID_PARAMS, "Unknown block: " + blockName));
            BlockState state = block.defaultBlockState();
            if (params.has("properties") && params.get("properties").isJsonObject()) {
                JsonObject props = params.getAsJsonObject("properties");
                for (Map.Entry<String, JsonElement> entry : props.entrySet()) {
                    state = applyBlockProperty(state, entry.getKey(), entry.getValue().getAsString());
                }
            }
            level.setBlock(pos, state, Block.UPDATE_ALL);
            return ok();
        }));

        dispatcher.register("server.world.get_block", params -> onServer(server, () -> {
            ServerLevel level = McVersionAdapter.resolveLevel(server, optString(params, "dimension"));
            BlockPos pos = requireBlockPos(params, "pos");
            return ServerSnapshots.block(level, pos);
        }));

        dispatcher.register("server.world.fill", params -> onServer(server, () -> fillArea(server, params)));
        dispatcher.register("server.world.clear_area", params -> onServer(server, () -> fillArea(server, params)));

        dispatcher.register("server.world.set_weather", params -> onServer(server, () -> {
            String weather = requireString(params, "weather");
            int duration = params.has("duration") && !params.get("duration").isJsonNull()
                    ? params.get("duration").getAsInt()
                    : 6000;
            McVersionAdapter.setWeather(server, weather, duration);
            return ok();
        }));

        dispatcher.register("server.world.set_time", params -> onServer(server, () -> {
            ServerLevel level = McVersionAdapter.resolveLevel(server, optString(params, "dimension"));
            long time = requireLong(params, "time");
            McVersionAdapter.setTime(server, level, time);
            return ok();
        }));

        dispatcher.register("server.world.spawn_entity", params -> onServer(server, () -> {
            ServerLevel level = McVersionAdapter.resolveLevel(server, optString(params, "dimension"));
            String entityName = requireString(params, "entity");
            double[] pos = requireVec3(params, "pos");
            EntityType<?> entityType = BuiltInRegistries.ENTITY_TYPE.getOptional(McVersionAdapter.parseId(entityName))
                    .orElseThrow(() -> new RpcError(RpcError.INVALID_PARAMS, "Unknown entity type: " + entityName));

            Entity entity = entityType.create(level, EntitySpawnReason.COMMAND);
            if (entity == null) {
                throw new RpcError(RpcError.GAME_STATE_ERROR, "Failed to create entity: " + entityName);
            }
            entity.snapTo(pos[0], pos[1], pos[2], 0.0f, 0.0f);
            if (params.has("nbt") && params.get("nbt").isJsonObject()) {
                McVersionAdapter.mergeEntityJsonNbt(entity, params.getAsJsonObject("nbt"), level.registryAccess());
                entity.snapTo(pos[0], pos[1], pos[2], entity.getYRot(), entity.getXRot());
            }
            if (!level.addFreshEntity(entity)) {
                throw new RpcError(RpcError.GAME_STATE_ERROR, "Level rejected entity spawn: " + entityName);
            }
            JsonObject res = new JsonObject();
            res.addProperty("uuid", entity.getStringUUID());
            return res;
        }));

        dispatcher.register("server.world.query_entities", params -> onServer(server, () -> {
            ServerLevel level = McVersionAdapter.resolveLevel(server, optString(params, "dimension"));
            double[] center = requireVec3(params, "center");
            double radius = params.has("radius") ? params.get("radius").getAsDouble() : 16.0;
            String filterType = optString(params, "entity_type");
            Identifier filterId = filterType != null ? McVersionAdapter.parseId(filterType) : null;

            AABB box = new AABB(
                    center[0] - radius, center[1] - radius, center[2] - radius,
                    center[0] + radius, center[1] + radius, center[2] + radius
            );
            List<Entity> found = level.getEntities((Entity) null, box, e -> {
                if (filterId == null) {
                    return true;
                }
                return filterId.equals(BuiltInRegistries.ENTITY_TYPE.getKey(e.getType()));
            });

            JsonArray arr = new JsonArray();
            for (Entity e : found) {
                arr.add(ServerSnapshots.entity(e, level.registryAccess()));
            }
            JsonObject res = new JsonObject();
            res.add("entities", arr);
            return res;
        }));

        dispatcher.register("server.player.query", params -> onServer(server, () -> {
            ServerPlayer player = requirePlayer(server, requireString(params, "name"));
            return ServerSnapshots.player(player, server);
        }));

        dispatcher.register("server.player.give", params -> onServer(server, () -> {
            ServerPlayer player = requirePlayer(server, requireString(params, "name"));
            String itemName = requireString(params, "item");
            int count = params.has("count") && !params.get("count").isJsonNull()
                    ? params.get("count").getAsInt()
                    : 1;
            Item item = BuiltInRegistries.ITEM.getOptional(McVersionAdapter.parseId(itemName))
                    .orElseThrow(() -> new RpcError(RpcError.INVALID_PARAMS, "Unknown item: " + itemName));
            ItemStack stack = new ItemStack(item, count);
            if (params.has("components") && !params.get("components").isJsonNull()) {
                McVersionAdapter.applyComponentsPatch(stack, params.get("components"), server.registryAccess());
            }
            if (!player.getInventory().add(stack)) {
                player.spawnAtLocation(player.level(), stack);
            }
            player.inventoryMenu.broadcastChanges();
            return ok();
        }));

        dispatcher.register("server.player.clear_inventory", params -> onServer(server, () -> {
            ServerPlayer player = requirePlayer(server, requireString(params, "name"));
            player.getInventory().clearContent();
            for (EquipmentSlot slot : EquipmentSlot.values()) {
                player.setItemSlot(slot, ItemStack.EMPTY);
            }
            player.inventoryMenu.broadcastChanges();
            return ok();
        }));

        dispatcher.register("server.player.teleport", params -> onServer(server, () -> {
            ServerPlayer player = requirePlayer(server, requireString(params, "name"));
            double[] pos = requireVec3(params, "pos");
            float yaw = params.has("yaw") && !params.get("yaw").isJsonNull()
                    ? params.get("yaw").getAsFloat()
                    : player.getYRot();
            float pitch = params.has("pitch") && !params.get("pitch").isJsonNull()
                    ? params.get("pitch").getAsFloat()
                    : player.getXRot();
            ServerLevel targetLevel = optString(params, "dimension") != null
                    ? McVersionAdapter.resolveLevel(server, optString(params, "dimension"))
                    : player.level();
            McVersionAdapter.teleportPlayer(player, targetLevel, pos[0], pos[1], pos[2], yaw, pitch);
            return ok();
        }));

        dispatcher.register("server.player.set_gamemode", params -> onServer(server, () -> {
            ServerPlayer player = requirePlayer(server, requireString(params, "name"));
            String modeName = requireString(params, "mode").toLowerCase();
            GameType mode = GameType.byName(modeName, null);
            if (mode == null) {
                throw new RpcError(RpcError.INVALID_PARAMS, "Unknown gamemode: " + modeName);
            }
            player.setGameMode(mode);
            return ok();
        }));

        dispatcher.register("server.container.query", params -> onServer(server, () -> {
            ServerLevel level = McVersionAdapter.resolveLevel(server, optString(params, "dimension"));
            BlockPos pos = requireBlockPos(params, "pos");
            BlockEntity be = level.getBlockEntity(pos);
            if (!(be instanceof Container container)) {
                throw new RpcError(RpcError.GAME_STATE_ERROR, "No container block entity at " + pos);
            }
            return ServerSnapshots.container(container, level.registryAccess());
        }));

        dispatcher.register("server.datapack.reload", params -> {
            CompletableFuture<JsonElement> future = new CompletableFuture<>();
            server.execute(() -> {
                try {
                    Collection<String> selected = server.getPackRepository().getSelectedIds();
                    server.reloadResources(selected).whenComplete((ignored, err) -> {
                        JsonObject res = new JsonObject();
                        JsonArray errs = new JsonArray();
                        if (err != null) {
                            res.addProperty("ok", false);
                            errs.add(err.getMessage() != null ? err.getMessage() : err.toString());
                        } else {
                            res.addProperty("ok", true);
                        }
                        res.add("errors", errs);
                        future.complete(res);
                    });
                } catch (Throwable t) {
                    future.completeExceptionally(t);
                }
            });
            return future;
        });

        dispatcher.register("server.gametest.run", params -> runGameTests(server, ticks, params));
    }

    private static CompletableFuture<JsonElement> runGameTests(MinecraftServer server, TickScheduler ticks, JsonObject params) {
        String selector = optString(params, "selector");
        CompletableFuture<JsonElement> resultFuture = new CompletableFuture<>();
        server.execute(() -> {
            try {
                var registryOpt = server.registryAccess().lookup(Registries.TEST_INSTANCE);
                if (registryOpt.isEmpty()) {
                    JsonObject empty = new JsonObject();
                    empty.addProperty("passed", 0);
                    empty.addProperty("failed", 0);
                    empty.add("cases", new JsonArray());
                    resultFuture.complete(empty);
                    return;
                }
                List<Holder.Reference<GameTestInstance>> matched = registryOpt.get().listElements()
                        .filter(ref -> selector == null || selector.isBlank()
                                || ref.key().identifier().toString().contains(selector))
                        .toList();
                if (matched.isEmpty()) {
                    JsonObject empty = new JsonObject();
                    empty.addProperty("passed", 0);
                    empty.addProperty("failed", 0);
                    empty.add("cases", new JsonArray());
                    resultFuture.complete(empty);
                    return;
                }

                List<GameTestBatch> batches = GameTestBatchFactory.divideIntoBatches(matched, GameTestBatchFactory.DIRECT, server);
                List<GameTestInfo> allInfos = batches.stream()
                        .flatMap(b -> b.gameTestInfos().stream())
                        .toList();
                MultipleTestTracker tracker = new MultipleTestTracker(allInfos);

                GameTestRunner runner = GameTestRunner.Builder.fromBatches(batches, server).build();
                runner.start();

                int maxWaitTicks = 20 * 120;
                ticks.runUntil(tracker::isDone, maxWaitTicks, () -> {
                    JsonObject res = new JsonObject();
                    int passed = 0;
                    int failed = 0;
                    JsonArray cases = new JsonArray();
                    for (GameTestInfo info : allInfos) {
                        JsonObject c = new JsonObject();
                        c.addProperty("name", info.id().toString());
                        boolean ok = info.hasSucceeded();
                        c.addProperty("passed", ok);
                        if (ok) {
                            passed++;
                        } else {
                            failed++;
                            Throwable err = info.getError();
                            c.addProperty("error", err != null ? err.getMessage() : "GameTest timed out or failed");
                        }
                        cases.add(c);
                    }
                    res.addProperty("passed", passed);
                    res.addProperty("failed", failed);
                    res.add("cases", cases);
                    resultFuture.complete(res);
                });
            } catch (Throwable t) {
                resultFuture.completeExceptionally(t);
            }
        });
        return resultFuture;
    }

    private static JsonElement fillArea(MinecraftServer server, JsonObject params) {
        ServerLevel level = McVersionAdapter.resolveLevel(server, optString(params, "dimension"));
        BlockPos from = requireBlockPos(params, "from");
        BlockPos to = requireBlockPos(params, "to");
        String blockName = optString(params, "block");
        Block block = blockName != null
                ? BuiltInRegistries.BLOCK.getOptional(McVersionAdapter.parseId(blockName))
                        .orElseThrow(() -> new RpcError(RpcError.INVALID_PARAMS, "Unknown block: " + blockName))
                : Blocks.AIR;
        BlockState state = block.defaultBlockState();

        int minX = Math.min(from.getX(), to.getX());
        int maxX = Math.max(from.getX(), to.getX());
        int minY = Math.min(from.getY(), to.getY());
        int maxY = Math.max(from.getY(), to.getY());
        int minZ = Math.min(from.getZ(), to.getZ());
        int maxZ = Math.max(from.getZ(), to.getZ());

        BlockPos.MutableBlockPos cursor = new BlockPos.MutableBlockPos();
        for (int x = minX; x <= maxX; x++) {
            for (int y = minY; y <= maxY; y++) {
                for (int z = minZ; z <= maxZ; z++) {
                    cursor.set(x, y, z);
                    level.setBlock(cursor, state, Block.UPDATE_ALL);
                }
            }
        }
        return ok();
    }

    @SuppressWarnings({"unchecked", "rawtypes"})
    private static BlockState applyBlockProperty(BlockState state, String name, String valueStr) {
        Property property = state.getBlock().getStateDefinition().getProperty(name);
        if (property == null) {
            throw new RpcError(RpcError.INVALID_PARAMS, "Unknown block property '" + name + "' for " + state.getBlock());
        }
        Optional<Comparable> parsed = property.getValue(valueStr);
        if (parsed.isEmpty()) {
            throw new RpcError(RpcError.INVALID_PARAMS, "Invalid value '" + valueStr + "' for property '" + name + "'");
        }
        return state.setValue(property, parsed.get());
    }

    private static CompletableFuture<JsonElement> onServer(MinecraftServer server, Supplier<JsonElement> action) {
        CompletableFuture<JsonElement> future = new CompletableFuture<>();
        server.execute(() -> {
            try {
                future.complete(action.get());
            } catch (Throwable t) {
                future.completeExceptionally(t);
            }
        });
        return future;
    }

    private static ServerPlayer requirePlayer(MinecraftServer server, String name) {
        ServerPlayer player = server.getPlayerList().getPlayerByName(name);
        if (player == null) {
            throw new RpcError(RpcError.GAME_STATE_ERROR, "Player not online: " + name);
        }
        return player;
    }

    private static JsonObject ok() {
        JsonObject obj = new JsonObject();
        obj.addProperty("ok", true);
        return obj;
    }

    private static String requireString(JsonObject params, String key) {
        if (!params.has(key) || params.get(key).isJsonNull()) {
            throw new RpcError(RpcError.INVALID_PARAMS, "Missing required string param: " + key);
        }
        return params.get(key).getAsString();
    }

    private static String optString(JsonObject params, String key) {
        if (!params.has(key) || params.get(key).isJsonNull()) {
            return null;
        }
        return params.get(key).getAsString();
    }

    private static long requireLong(JsonObject params, String key) {
        if (!params.has(key) || params.get(key).isJsonNull()) {
            throw new RpcError(RpcError.INVALID_PARAMS, "Missing required number param: " + key);
        }
        return params.get(key).getAsLong();
    }

    private static BlockPos requireBlockPos(JsonObject params, String key) {
        if (!params.has(key) || !params.get(key).isJsonArray()) {
            throw new RpcError(RpcError.INVALID_PARAMS, "Missing required [x,y,z] array param: " + key);
        }
        JsonArray arr = params.getAsJsonArray(key);
        if (arr.size() != 3) {
            throw new RpcError(RpcError.INVALID_PARAMS, "Param '" + key + "' must have exactly 3 elements");
        }
        return new BlockPos(arr.get(0).getAsInt(), arr.get(1).getAsInt(), arr.get(2).getAsInt());
    }

    private static double[] requireVec3(JsonObject params, String key) {
        if (!params.has(key) || !params.get(key).isJsonArray()) {
            throw new RpcError(RpcError.INVALID_PARAMS, "Missing required [x,y,z] array param: " + key);
        }
        JsonArray arr = params.getAsJsonArray(key);
        if (arr.size() != 3) {
            throw new RpcError(RpcError.INVALID_PARAMS, "Param '" + key + "' must have exactly 3 elements");
        }
        return new double[]{arr.get(0).getAsDouble(), arr.get(1).getAsDouble(), arr.get(2).getAsDouble()};
    }
}

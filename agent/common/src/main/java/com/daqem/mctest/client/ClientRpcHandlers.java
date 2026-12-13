package com.daqem.mctest.client;

import com.daqem.mctest.compat.McVersionAdapter;
import com.daqem.mctest.rpc.RpcDispatcher;
import com.daqem.mctest.rpc.RpcError;
import com.daqem.mctest.rpc.TickScheduler;
import com.daqem.mctest.server.ServerSnapshots;
import com.google.gson.JsonArray;
import com.google.gson.JsonElement;
import com.google.gson.JsonObject;
import com.mojang.blaze3d.platform.Window;
import net.minecraft.client.Minecraft;
import net.minecraft.client.Screenshot;
import net.minecraft.client.gui.components.AbstractWidget;
import net.minecraft.client.gui.screens.ConnectScreen;
import net.minecraft.client.gui.screens.DisconnectedScreen;
import net.minecraft.client.gui.screens.Screen;
import net.minecraft.client.gui.screens.TitleScreen;
import net.minecraft.client.multiplayer.ServerData;
import net.minecraft.client.multiplayer.resolver.ServerAddress;
import net.minecraft.network.QueryProperties;
import net.minecraft.client.player.LocalPlayer;
import net.minecraft.client.resources.language.I18n;
import net.minecraft.core.HolderLookup;
import net.minecraft.core.registries.Registries;
import net.minecraft.world.entity.EquipmentSlot;
import net.minecraft.world.entity.player.Inventory;
import net.minecraft.world.item.ItemStack;
import net.minecraft.world.level.GameType;
import net.minecraft.world.level.LevelSettings;
import net.minecraft.world.level.WorldDataConfiguration;
import net.minecraft.world.level.levelgen.WorldOptions;
import net.minecraft.world.level.levelgen.presets.WorldPresets;

import java.nio.file.Files;
import java.nio.file.Path;
import java.util.concurrent.CompletableFuture;
import java.util.function.Supplier;

/**
 * Registers all {@code client.*} JSON-RPC methods, marshaling every game/UI mutation
 * onto the Minecraft client render thread via {@code Minecraft.getInstance().execute(...)}.
 */
public final class ClientRpcHandlers {
    private ClientRpcHandlers() {}

    public static void register(RpcDispatcher dispatcher, Minecraft mc, TickScheduler ticks) {
        dispatcher.register("client.wait_ticks", params -> {
            int count = params.has("ticks") ? params.get("ticks").getAsInt() : 1;
            return ticks.waitTicks(count).thenApply(tick -> {
                JsonObject res = new JsonObject();
                res.addProperty("client_tick", tick);
                return res;
            });
        });

        dispatcher.register("client.connect", params -> {
            String host = optString(params, "host");
            if (host == null || host.isBlank()) {
                host = "127.0.0.1";
            }
            if (!params.has("port")) {
                throw new RpcError(RpcError.INVALID_PARAMS, "Missing required 'port' param");
            }
            int port = params.get("port").getAsInt();
            long timeoutMs = params.has("timeout_ms") && !params.get("timeout_ms").isJsonNull()
                    ? params.get("timeout_ms").getAsLong()
                    : 30_000L;
            int maxTicks = Math.max(20, (int) (timeoutMs / 50L));

            String finalHost = host;
            CompletableFuture<JsonElement> future = new CompletableFuture<>();
            mc.execute(() -> {
                try {
                    Screen parent = mc.gui.screen() != null ? mc.gui.screen() : new TitleScreen();
                    ServerAddress addr = new ServerAddress(finalHost, port, QueryProperties.EMPTY);
                    ServerData data = new ServerData("mc-test", finalHost + ":" + port, ServerData.Type.OTHER);
                    ConnectScreen.startConnecting(parent, mc, addr, data, false, null);

                    ticks.runUntil(() -> {
                        Screen cur = mc.gui.screen();
                        if (cur instanceof DisconnectedScreen disconnected) {
                            String detail = ScreenInspector.collectWidgets(disconnected).stream()
                                    .map(w -> w.getMessage() != null ? w.getMessage().getString() : "")
                                    .filter(s -> !s.isBlank())
                                    .reduce((a, b) -> a + " | " + b)
                                    .orElse(disconnected.getTitle().getString());
                            throw new RpcError(RpcError.GAME_STATE_ERROR,
                                    "Disconnected while connecting: " + detail);
                        }
                        return mc.level != null && mc.player != null && !(cur instanceof ConnectScreen);
                    }, maxTicks, null).whenComplete((connected, err) -> {
                        if (err != null) {
                            future.completeExceptionally(err);
                        } else if (!Boolean.TRUE.equals(connected) || mc.player == null) {
                            future.completeExceptionally(new RpcError(RpcError.TIMEOUT_ERROR,
                                    "Timed out connecting to " + finalHost + ":" + port));
                        } else {
                            JsonObject res = new JsonObject();
                            res.addProperty("connected", true);
                            res.addProperty("player_uuid", mc.player.getStringUUID());
                            future.complete(res);
                        }
                    });
                } catch (Throwable t) {
                    future.completeExceptionally(t);
                }
            });
            return future;
        });

        dispatcher.register("client.disconnect", params -> onClient(mc, () -> {
            if (mc.level != null) {
                mc.disconnectWithProgressScreen(false);
                mc.gui.setScreen(new TitleScreen());
            }
            return ok();
        }));

        dispatcher.register("client.create_singleplayer", params -> {
            String name = requireString(params, "name");
            boolean flat = params.has("flat") && params.get("flat").getAsBoolean();
            String modeStr = optString(params, "gamemode");
            GameType gameType = modeStr != null ? GameType.byName(modeStr.toLowerCase(), GameType.SURVIVAL) : GameType.SURVIVAL;

            CompletableFuture<JsonElement> future = new CompletableFuture<>();
            mc.execute(() -> {
                try {
                    LevelSettings settings = new LevelSettings(
                            name,
                            gameType,
                            LevelSettings.DifficultySettings.DEFAULT,
                            true,
                            WorldDataConfiguration.DEFAULT
                    );
                    WorldOptions options = new WorldOptions(1L, false, false);
                    Screen parent = mc.gui.screen() != null ? mc.gui.screen() : new TitleScreen();
                    mc.createWorldOpenFlows().createFreshLevel(
                            name,
                            settings,
                            options,
                            registries -> registries.lookupOrThrow(Registries.WORLD_PRESET)
                                    .getOrThrow(flat ? WorldPresets.FLAT : WorldPresets.NORMAL)
                                    .value()
                                    .createWorldDimensions(),
                            parent
                    );
                    ticks.runUntil(() -> mc.level != null && mc.player != null && mc.gui.screen() == null, 20 * 60, null)
                            .whenComplete((ready, err) -> {
                                if (err != null) {
                                    future.completeExceptionally(err);
                                } else if (!Boolean.TRUE.equals(ready)) {
                                    future.completeExceptionally(new RpcError(RpcError.TIMEOUT_ERROR, "Timed out creating singleplayer world"));
                                } else {
                                    future.complete(ok());
                                }
                            });
                } catch (Throwable t) {
                    future.completeExceptionally(t);
                }
            });
            return future;
        });

        dispatcher.register("client.chat.send", params -> onClient(mc, () -> {
            String message = requireString(params, "message");
            if (mc.player == null || mc.getConnection() == null) {
                throw new RpcError(RpcError.GAME_STATE_ERROR, "Cannot send chat: not connected to a server");
            }
            if (message.startsWith("/")) {
                mc.getConnection().sendCommand(message.substring(1));
            } else {
                mc.getConnection().sendChat(message);
            }
            return ok();
        }));

        dispatcher.register("client.input.key", params -> {
            String key = requireString(params, "key");
            String action = optString(params, "action");
            if (action == null) {
                action = "tap";
            }
            int modifiers = params.has("modifiers") && !params.get("modifiers").isJsonNull()
                    ? params.get("modifiers").getAsInt()
                    : 0;
            int holdTicks = params.has("hold_ticks") && !params.get("hold_ticks").isJsonNull()
                    ? params.get("hold_ticks").getAsInt()
                    : 0;
            String finalAction = action;
            return onClientAsync(mc, () -> ClientInputDriver.key(mc, ticks, key, finalAction, modifiers, holdTicks));
        });

        dispatcher.register("client.input.char", params -> onClient(mc, () ->
                ClientInputDriver.charTyped(mc, requireString(params, "text"))
        ));

        dispatcher.register("client.input.mouse_move", params -> onClient(mc, () -> {
            double x = requireDouble(params, "x");
            double y = requireDouble(params, "y");
            boolean scaled = !params.has("scaled") || params.get("scaled").getAsBoolean();
            return ClientInputDriver.mouseMove(mc, x, y, scaled);
        }));

        dispatcher.register("client.input.mouse_button", params -> onClient(mc, () -> {
            String button = requireString(params, "button");
            String action = optString(params, "action");
            if (action == null) {
                action = "click";
            }
            Double x = params.has("x") && !params.get("x").isJsonNull() ? params.get("x").getAsDouble() : null;
            Double y = params.has("y") && !params.get("y").isJsonNull() ? params.get("y").getAsDouble() : null;
            return ClientInputDriver.mouseButton(mc, button, action, x, y);
        }));

        dispatcher.register("client.input.scroll", params -> onClient(mc, () -> {
            double dx = params.has("delta_x") && !params.get("delta_x").isJsonNull() ? params.get("delta_x").getAsDouble() : 0.0;
            double dy = requireDouble(params, "delta_y");
            Double x = params.has("x") && !params.get("x").isJsonNull() ? params.get("x").getAsDouble() : null;
            Double y = params.has("y") && !params.get("y").isJsonNull() ? params.get("y").getAsDouble() : null;
            return ClientInputDriver.scroll(mc, dx, dy, x, y);
        }));

        dispatcher.register("client.input.move", params -> {
            boolean forward = optBool(params, "forward");
            boolean back = optBool(params, "back");
            boolean left = optBool(params, "left");
            boolean right = optBool(params, "right");
            boolean jump = optBool(params, "jump");
            boolean sprint = optBool(params, "sprint");
            boolean sneak = optBool(params, "sneak");
            int moveTicks = params.has("ticks") ? params.get("ticks").getAsInt() : 5;
            return onClientAsync(mc, () -> ClientInputDriver.move(mc, ticks, forward, back, left, right, jump, sprint, sneak, moveTicks));
        });

        dispatcher.register("client.input.look", params -> onClient(mc, () ->
                ClientInputDriver.look(mc, (float) requireDouble(params, "yaw"), (float) requireDouble(params, "pitch"))
        ));

        dispatcher.register("client.input.attack", params -> {
            int hold = params.has("hold_ticks") && !params.get("hold_ticks").isJsonNull()
                    ? params.get("hold_ticks").getAsInt() : 1;
            return onClientAsync(mc, () -> ClientInputDriver.holdKeyMapping(mc, ticks, mc.options.keyAttack, hold));
        });

        dispatcher.register("client.input.use_item", params -> {
            int hold = params.has("hold_ticks") && !params.get("hold_ticks").isJsonNull()
                    ? params.get("hold_ticks").getAsInt() : 1;
            return onClientAsync(mc, () -> ClientInputDriver.holdKeyMapping(mc, ticks, mc.options.keyUse, hold));
        });

        dispatcher.register("client.screen.inspect", params -> onClient(mc, () -> ScreenInspector.inspect(mc)));

        dispatcher.register("client.screen.click_widget", params -> onClient(mc, () -> {
            Screen screen = mc.gui.screen();
            if (screen == null) {
                throw new RpcError(RpcError.GAME_STATE_ERROR, "No screen is currently open");
            }
            String text = optString(params, "text");
            Integer index = params.has("index") && !params.get("index").isJsonNull()
                    ? params.get("index").getAsInt() : null;
            String className = optString(params, "class_name");
            AbstractWidget widget = ScreenInspector.findWidget(screen, text, index, className);
            if (widget == null) {
                throw new RpcError(RpcError.GAME_STATE_ERROR, "No matching visible widget found on " + screen.getClass().getName());
            }
            double cx = widget.getX() + widget.getWidth() / 2.0;
            double cy = widget.getY() + widget.getHeight() / 2.0;
            ClientInputDriver.mouseButton(mc, "left", "click", cx, cy);
            JsonObject res = new JsonObject();
            res.addProperty("clicked", true);
            res.addProperty("x", cx);
            res.addProperty("y", cy);
            return res;
        }));

        dispatcher.register("client.screen.close", params -> onClient(mc, () -> {
            mc.gui.setScreen(null);
            return ok();
        }));

        dispatcher.register("client.window.resize", params -> onClient(mc, () -> {
            int width = (int) requireDouble(params, "width");
            int height = (int) requireDouble(params, "height");
            Window window = mc.getWindow();
            window.setWindowed(width, height);
            JsonObject res = new JsonObject();
            res.addProperty("gui_width", window.getGuiScaledWidth());
            res.addProperty("gui_height", window.getGuiScaledHeight());
            return res;
        }));

        dispatcher.register("client.i18n.get", params -> onClient(mc, () -> {
            String key = requireString(params, "key");
            Object[] args = new Object[0];
            if (params.has("args") && params.get("args").isJsonArray()) {
                JsonArray arr = params.getAsJsonArray("args");
                args = new Object[arr.size()];
                for (int i = 0; i < arr.size(); i++) {
                    args[i] = arr.get(i).getAsString();
                }
            }
            JsonObject res = new JsonObject();
            res.addProperty("value", I18n.get(key, args));
            return res;
        }));

        dispatcher.register("client.screenshot", params -> {
            String pathStr = requireString(params, "path");
            int downscale = params.has("downscale") && !params.get("downscale").isJsonNull()
                    ? Math.max(1, params.get("downscale").getAsInt())
                    : 1;
            CompletableFuture<JsonElement> future = new CompletableFuture<>();
            mc.execute(() -> {
                try {
                    Path outPath = Path.of(pathStr).toAbsolutePath();
                    if (outPath.getParent() != null) {
                        Files.createDirectories(outPath.getParent());
                    }
                    Screenshot.takeScreenshot(mc.gameRenderer.mainRenderTarget(), downscale, image -> {
                        try (image) {
                            image.writeToFile(outPath);
                            JsonObject res = new JsonObject();
                            res.addProperty("path", outPath.toString());
                            res.addProperty("width", image.getWidth());
                            res.addProperty("height", image.getHeight());
                            future.complete(res);
                        } catch (Throwable t) {
                            future.completeExceptionally(t);
                        }
                    });
                } catch (Throwable t) {
                    future.completeExceptionally(t);
                }
            });
            return future;
        });

        dispatcher.register("client.player.query", params -> onClient(mc, () -> {
            LocalPlayer player = mc.player;
            if (player == null) {
                throw new RpcError(RpcError.GAME_STATE_ERROR, "Client player is null (not in a world)");
            }
            HolderLookup.Provider registries = player.level().registryAccess();
            JsonObject obj = new JsonObject();
            obj.addProperty("name", player.getGameProfile().name());
            obj.addProperty("uuid", player.getStringUUID());
            obj.add("pos", ServerSnapshots.vec3(player.position()));
            obj.add("velocity", ServerSnapshots.vec3(player.getDeltaMovement()));
            obj.addProperty("yaw", player.getYRot());
            obj.addProperty("pitch", player.getXRot());
            obj.addProperty("health", player.getHealth());
            obj.addProperty("dimension", player.level().dimension().identifier().toString());
            Screen screen = mc.gui.screen();
            if (screen != null) {
                obj.addProperty("screen_class", screen.getClass().getName());
            }

            JsonArray invArr = new JsonArray();
            Inventory inv = player.getInventory();
            for (int i = 0; i < inv.getNonEquipmentItems().size(); i++) {
                ItemStack stack = inv.getNonEquipmentItems().get(i);
                if (!stack.isEmpty()) {
                    invArr.add(ServerSnapshots.itemStack(i, stack, registries));
                }
            }
            ItemStack offhand = player.getItemBySlot(EquipmentSlot.OFFHAND);
            if (!offhand.isEmpty()) {
                invArr.add(ServerSnapshots.itemStack(Inventory.SLOT_OFFHAND, offhand, registries));
            }
            obj.add("inventory", invArr);
            return obj;
        }));
    }

    private static CompletableFuture<JsonElement> onClient(Minecraft mc, Supplier<JsonElement> action) {
        CompletableFuture<JsonElement> future = new CompletableFuture<>();
        mc.execute(() -> {
            try {
                future.complete(action.get());
            } catch (Throwable t) {
                future.completeExceptionally(t);
            }
        });
        return future;
    }

    private static CompletableFuture<JsonElement> onClientAsync(Minecraft mc, Supplier<CompletableFuture<JsonElement>> action) {
        CompletableFuture<JsonElement> future = new CompletableFuture<>();
        mc.execute(() -> {
            try {
                action.get().whenComplete((val, err) -> {
                    if (err != null) {
                        future.completeExceptionally(err);
                    } else {
                        future.complete(val);
                    }
                });
            } catch (Throwable t) {
                future.completeExceptionally(t);
            }
        });
        return future;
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

    private static double requireDouble(JsonObject params, String key) {
        if (!params.has(key) || params.get(key).isJsonNull()) {
            throw new RpcError(RpcError.INVALID_PARAMS, "Missing required number param: " + key);
        }
        return params.get(key).getAsDouble();
    }

    private static boolean optBool(JsonObject params, String key) {
        return params.has(key) && !params.get(key).isJsonNull() && params.get(key).getAsBoolean();
    }
}

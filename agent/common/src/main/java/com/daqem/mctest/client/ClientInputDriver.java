package com.daqem.mctest.client;

import com.daqem.mctest.rpc.RpcError;
import com.daqem.mctest.rpc.TickScheduler;
import com.google.gson.JsonArray;
import com.google.gson.JsonElement;
import com.google.gson.JsonObject;
import com.mojang.blaze3d.platform.InputConstants;
import com.mojang.blaze3d.platform.Window;
import net.minecraft.client.KeyMapping;
import net.minecraft.client.Minecraft;
import net.minecraft.client.input.CharacterEvent;
import net.minecraft.client.input.KeyEvent;
import net.minecraft.client.input.MouseButtonInfo;
import net.minecraft.client.player.LocalPlayer;

import java.util.concurrent.CompletableFuture;

/**
 * Deterministic client input driver for Minecraft 26.3 (SDL3 keycodes & mouse buttons 1/2/3).
 */
public final class ClientInputDriver {
    private ClientInputDriver() {}

    public static CompletableFuture<JsonElement> key(
            Minecraft mc,
            TickScheduler ticks,
            String keyName,
            String action,
            int modifiers,
            int holdTicks
    ) {
        InputConstants.Key key;
        try {
            key = InputConstants.getKey(keyName);
        } catch (IllegalArgumentException e) {
            throw new RpcError(RpcError.INVALID_PARAMS, "Unknown InputConstants key: " + keyName, e);
        }

        long handle = mc.getWindow().handle();
        KeyEvent event = new KeyEvent(key.getValue(), key.getValue(), modifiers, false);

        return switch (action.toLowerCase()) {
            case "press" -> {
                mc.keyboardHandler.keyPress(handle, 1, event);
                yield CompletableFuture.completedFuture(ok());
            }
            case "release" -> {
                mc.keyboardHandler.keyPress(handle, 0, event);
                yield CompletableFuture.completedFuture(ok());
            }
            case "tap" -> {
                mc.keyboardHandler.keyPress(handle, 1, event);
                if (holdTicks <= 0) {
                    mc.keyboardHandler.keyPress(handle, 0, event);
                    yield CompletableFuture.completedFuture(ok());
                } else {
                    yield ticks.waitTicks(holdTicks).thenApply(ignored -> {
                        mc.keyboardHandler.keyPress(handle, 0, event);
                        return ok();
                    });
                }
            }
            default -> throw new RpcError(RpcError.INVALID_PARAMS, "Unknown key action: " + action + " (expected press|release|tap)");
        };
    }

    public static JsonElement charTyped(Minecraft mc, String text) {
        long handle = mc.getWindow().handle();
        text.codePoints().forEach(cp -> mc.keyboardHandler.charTyped(handle, new CharacterEvent(cp)));
        return ok();
    }

    public static JsonElement mouseMove(Minecraft mc, double x, double y, boolean scaled) {
        Window window = mc.getWindow();
        double rawX = x;
        double rawY = y;
        if (scaled) {
            rawX = x * (double) window.getScreenWidth() / Math.max(1.0, (double) window.getGuiScaledWidth());
            rawY = y * (double) window.getScreenHeight() / Math.max(1.0, (double) window.getGuiScaledHeight());
        }
        long handle = window.handle();
        mc.mouseHandler.onMove(handle, rawX, rawY, 0.0, 0.0);
        return ok();
    }

    public static JsonElement mouseButton(
            Minecraft mc,
            String buttonName,
            String action,
            Double optX,
            Double optY
    ) {
        int sdlButton = switch (buttonName.toLowerCase()) {
            case "left", "1" -> 1;
            case "middle", "2" -> 2;
            case "right", "3" -> 3;
            default -> throw new RpcError(RpcError.INVALID_PARAMS, "Unknown mouse button: " + buttonName + " (expected left|middle|right)");
        };

        if (optX != null && optY != null) {
            mouseMove(mc, optX, optY, true);
        }

        long handle = mc.getWindow().handle();
        MouseButtonInfo info = new MouseButtonInfo(sdlButton, 0);
        switch (action.toLowerCase()) {
            case "press" -> mc.mouseHandler.onButton(handle, info, 1);
            case "release" -> mc.mouseHandler.onButton(handle, info, 0);
            case "click" -> {
                mc.mouseHandler.onButton(handle, info, 1);
                mc.mouseHandler.onButton(handle, info, 0);
            }
            default -> throw new RpcError(RpcError.INVALID_PARAMS, "Unknown mouse action: " + action + " (expected press|release|click)");
        }
        return ok();
    }

    public static JsonElement scroll(Minecraft mc, double dx, double dy, Double optX, Double optY) {
        if (optX != null && optY != null) {
            mouseMove(mc, optX, optY, true);
        }
        mc.mouseHandler.onScroll(mc.getWindow().handle(), dx, dy);
        return ok();
    }

    public static CompletableFuture<JsonElement> move(
            Minecraft mc,
            TickScheduler ticks,
            boolean forward,
            boolean back,
            boolean left,
            boolean right,
            boolean jump,
            boolean sprint,
            boolean sneak,
            int durationTicks
    ) {
        if (mc.player == null) {
            throw new RpcError(RpcError.GAME_STATE_ERROR, "Cannot move: client player is null");
        }
        int count = Math.max(1, durationTicks);
        Runnable apply = () -> {
            mc.options.keyUp.setDown(forward);
            mc.options.keyDown.setDown(back);
            mc.options.keyLeft.setDown(left);
            mc.options.keyRight.setDown(right);
            mc.options.keyJump.setDown(jump);
            mc.options.keySprint.setDown(sprint);
            mc.options.keyShift.setDown(sneak);
        };
        Runnable release = () -> {
            mc.options.keyUp.setDown(false);
            mc.options.keyDown.setDown(false);
            mc.options.keyLeft.setDown(false);
            mc.options.keyRight.setDown(false);
            mc.options.keyJump.setDown(false);
            mc.options.keySprint.setDown(false);
            mc.options.keyShift.setDown(false);
        };

        apply.run();
        return ticks.runUntil(() -> {
            apply.run();
            return false;
        }, count, release).thenApply(ignored -> {
            JsonObject res = new JsonObject();
            JsonArray endPos = new JsonArray();
            LocalPlayer p = mc.player;
            if (p != null) {
                endPos.add(p.getX());
                endPos.add(p.getY());
                endPos.add(p.getZ());
            } else {
                endPos.add(0.0);
                endPos.add(0.0);
                endPos.add(0.0);
            }
            res.add("end_pos", endPos);
            return res;
        });
    }

    public static JsonElement look(Minecraft mc, float yaw, float pitch) {
        LocalPlayer player = mc.player;
        if (player == null) {
            throw new RpcError(RpcError.GAME_STATE_ERROR, "Cannot look: client player is null");
        }
        player.setYRot(yaw);
        player.setXRot(pitch);
        player.setYHeadRot(yaw);
        return ok();
    }

    public static CompletableFuture<JsonElement> holdKeyMapping(
            Minecraft mc,
            TickScheduler ticks,
            KeyMapping mapping,
            int holdTicks
    ) {
        if (mc.player == null) {
            throw new RpcError(RpcError.GAME_STATE_ERROR, "Client player is null");
        }
        InputConstants.Key key = mapping.getDefaultKey();
        KeyMapping.set(key, true);
        KeyMapping.click(key);
        mapping.setDown(true);

        if (holdTicks <= 1) {
            return ticks.waitTicks(1).thenApply(ignored -> {
                KeyMapping.set(key, false);
                mapping.setDown(false);
                return ok();
            });
        }
        return ticks.runUntil(() -> {
            mapping.setDown(true);
            return false;
        }, holdTicks, () -> {
            KeyMapping.set(key, false);
            mapping.setDown(false);
        }).thenApply(ignored -> ok());
    }

    private static JsonObject ok() {
        JsonObject obj = new JsonObject();
        obj.addProperty("ok", true);
        return obj;
    }
}

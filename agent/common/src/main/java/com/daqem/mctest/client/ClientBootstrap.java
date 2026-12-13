package com.daqem.mctest.client;

import com.daqem.mctest.McTestAgent;
import com.daqem.mctest.api.McTestExtension;
import com.daqem.mctest.rpc.RpcDispatcher;
import com.daqem.mctest.rpc.TickScheduler;
import com.google.gson.JsonObject;
import net.minecraft.client.Minecraft;
import net.minecraft.client.gui.screens.Screen;
import net.minecraft.network.chat.Component;

import java.util.concurrent.atomic.AtomicBoolean;

/**
 * Client-only lifecycle hooks kept separate from {@link McTestAgent} so dedicated servers
 * never touch {@code net.minecraft.client.*} classes.
 */
public final class ClientBootstrap {
    private static final TickScheduler clientTickScheduler = new TickScheduler();
    private static final AtomicBoolean clientReadyEmitted = new AtomicBoolean(false);
    private static int ticksAfterOverlayGone = 0;

    private ClientBootstrap() {}

    public static void onClientTick(Minecraft mc) {
        if (!McTestAgent.isEnabled() || !"client".equals(McTestAgent.configuredRole())) {
            return;
        }
        if (!clientReadyEmitted.get()) {
            if (mc.gui != null && mc.gui.overlay() == null && mc.gui.screen() != null) {
                ticksAfterOverlayGone++;
                if (ticksAfterOverlayGone >= 2 && clientReadyEmitted.compareAndSet(false, true)) {
                    startClientRpc(mc);
                }
            }
        }
        clientTickScheduler.onTick();
    }

    public static void onClientStopping() {
        if (!McTestAgent.isEnabled() || !"client".equals(McTestAgent.configuredRole())) {
            return;
        }
        clientTickScheduler.failAll("Client is stopping");
        McTestAgent.stopRpcServer();
        clientReadyEmitted.set(false);
    }

    public static void onScreenChanged(Screen screen) {
        if (!McTestAgent.isEnabled() || !"client".equals(McTestAgent.configuredRole())) {
            return;
        }
        JsonObject params = new JsonObject();
        if (screen != null) {
            params.addProperty("class_name", screen.getClass().getName());
            params.addProperty("title", screen.getTitle() != null ? screen.getTitle().getString() : "");
        }
        McTestAgent.broadcastEvent("event.screen_changed", params);
    }

    public static void onChatMessage(Component contents) {
        if (!McTestAgent.isEnabled() || !"client".equals(McTestAgent.configuredRole())) {
            return;
        }
        if (contents == null) {
            return;
        }
        JsonObject params = new JsonObject();
        params.addProperty("text", contents.getString());
        McTestAgent.broadcastEvent("event.chat", params);
    }

    private static void startClientRpc(Minecraft mc) {
        RpcDispatcher disp = new RpcDispatcher();
        McTestAgent.registerSystemMethods(disp, "client", () -> mc.execute(mc::stop));
        ClientRpcHandlers.register(disp, mc, clientTickScheduler);
        for (McTestExtension ext : McTestAgent.extensions()) {
            ext.registerClientMethods(disp.scoped("ext." + ext.namespace()));
        }
        McTestAgent.startRpcServer(disp, "client");
    }
}

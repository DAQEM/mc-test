package com.daqem.mctest;

import com.daqem.mctest.api.McTestExtension;
import com.daqem.mctest.compat.McVersionAdapter;
import com.daqem.mctest.diagnostics.LogCaptureAppender;
import com.daqem.mctest.diagnostics.MixinAuditor;
import com.daqem.mctest.rpc.RpcDispatcher;
import com.daqem.mctest.rpc.RpcWebSocketServer;
import com.daqem.mctest.rpc.TickScheduler;
import com.daqem.mctest.server.ServerRpcHandlers;
import com.google.gson.JsonArray;
import com.google.gson.JsonObject;
import net.minecraft.server.MinecraftServer;
import net.minecraft.server.level.ServerPlayer;
import org.slf4j.Logger;
import org.slf4j.LoggerFactory;

import java.util.ArrayList;
import java.util.Collections;
import java.util.List;
import java.util.ServiceLoader;
import java.util.concurrent.CompletableFuture;
import java.util.concurrent.atomic.AtomicBoolean;

/**
 * Bootstrap and lifecycle coordinator for mc-test-agent.
 * Dormant unless {@code -Dmc.test.rpc.port} is configured.
 */
public final class McTestAgent {
    public static final String MOD_ID = "mctest";
    public static final Logger LOGGER = LoggerFactory.getLogger("mc-test-agent");
    private static final String READY_MARKER = "[MC_TEST_READY]";

    private static volatile LoaderBridge loaderBridge;
    private static volatile boolean enabled = false;
    private static volatile int configuredPort = -1;
    private static volatile String configuredToken = "";
    private static volatile String configuredRole = "server";

    private static volatile LogCaptureAppender logCapture;
    private static volatile RpcDispatcher dispatcher;
    private static volatile RpcWebSocketServer wsServer;
    private static final TickScheduler serverTickScheduler = new TickScheduler();
    private static final List<McTestExtension> extensions = new ArrayList<>();
    private static final AtomicBoolean serverReadyEmitted = new AtomicBoolean(false);
    private static volatile MinecraftServer activeServer;

    private McTestAgent() {}

    public static synchronized void init(LoaderBridge bridge) {
        loaderBridge = bridge;
        String portProp = System.getProperty("mc.test.rpc.port");
        if (portProp == null || portProp.isBlank()) {
            return;
        }
        try {
            configuredPort = Integer.parseInt(portProp.trim());
        } catch (NumberFormatException e) {
            LOGGER.error("Invalid mc.test.rpc.port: {}", portProp);
            return;
        }
        configuredToken = System.getProperty("mc.test.rpc.token", "");
        configuredRole = System.getProperty("mc.test.role", "server").trim().toLowerCase();
        enabled = true;

        logCapture = LogCaptureAppender.install(McTestAgent::broadcastEvent);
        Thread.UncaughtExceptionHandler previous = Thread.getDefaultUncaughtExceptionHandler();
        Thread.setDefaultUncaughtExceptionHandler((thread, throwable) -> {
            if (logCapture != null) {
                logCapture.recordUncaughtException(thread, throwable);
            }
            if (previous != null) {
                previous.uncaughtException(thread, throwable);
            }
        });

        extensions.clear();
        for (McTestExtension ext : ServiceLoader.load(McTestExtension.class)) {
            extensions.add(ext);
        }
        LOGGER.info("mc-test-agent initialized (role={}, loader={}, port={}, extensions={})",
                configuredRole, bridge.loaderName(), configuredPort, extensions.size());
    }

    public static boolean isEnabled() {
        return enabled;
    }

    public static String configuredRole() {
        return configuredRole;
    }

    public static TickScheduler serverTickScheduler() {
        return serverTickScheduler;
    }

    public static List<McTestExtension> extensions() {
        return Collections.unmodifiableList(extensions);
    }

    public static void broadcastEvent(String method, JsonObject params) {
        RpcWebSocketServer srv = wsServer;
        if (srv != null) {
            srv.broadcastNotification(method, params);
        }
    }

    public static void onServerTick(MinecraftServer server) {
        if (!enabled) {
            return;
        }
        activeServer = server;
        if ("server".equals(configuredRole) && serverReadyEmitted.compareAndSet(false, true)) {
            startServerRpc(server);
        }
        serverTickScheduler.onTick();
    }

    public static void onServerStopping(MinecraftServer server) {
        if (!enabled) {
            return;
        }
        serverTickScheduler.failAll("Server is stopping");
        if ("server".equals(configuredRole)) {
            stopRpcServer();
        }
        activeServer = null;
        serverReadyEmitted.set(false);
    }

    public static void onPlayerJoined(ServerPlayer player) {
        if (!enabled) {
            return;
        }
        JsonObject params = new JsonObject();
        params.addProperty("name", player.getGameProfile().name());
        params.addProperty("uuid", player.getStringUUID());
        broadcastEvent("event.player_joined", params);
    }

    public static void onPlayerLeft(ServerPlayer player) {
        if (!enabled) {
            return;
        }
        JsonObject params = new JsonObject();
        params.addProperty("name", player.getGameProfile().name());
        params.addProperty("uuid", player.getStringUUID());
        broadcastEvent("event.player_left", params);
    }

    private static void startServerRpc(MinecraftServer server) {
        RpcDispatcher disp = new RpcDispatcher();
        registerSystemMethods(disp, "server", () -> server.execute(() -> server.halt(false)));
        ServerRpcHandlers.register(disp, server, serverTickScheduler);
        for (McTestExtension ext : extensions) {
            ext.registerServerMethods(disp.scoped("ext." + ext.namespace()));
        }
        startRpcServer(disp, "server");
    }

    public static void registerSystemMethods(RpcDispatcher disp, String role, Runnable shutdownAction) {
        disp.register("system.hello", params -> {
            JsonObject res = new JsonObject();
            res.addProperty("role", role);
            res.addProperty("loader", loaderBridge != null ? loaderBridge.loaderName() : "unknown");
            res.addProperty("mc_version", McVersionAdapter.MC_VERSION);

            JsonArray mods = new JsonArray();
            if (loaderBridge != null) {
                for (LoaderBridge.ModDescriptor m : loaderBridge.loadedMods()) {
                    JsonObject obj = new JsonObject();
                    obj.addProperty("id", m.id());
                    obj.addProperty("version", m.version());
                    mods.add(obj);
                }
            }
            res.add("mods", mods);

            JsonArray exts = new JsonArray();
            for (McTestExtension ext : extensions) {
                exts.add(ext.namespace());
            }
            res.add("extensions", exts);
            return CompletableFuture.completedFuture(res);
        });

        disp.register("system.audit_mixins", params ->
                CompletableFuture.completedFuture(MixinAuditor.audit())
        );

        disp.register("system.drain_errors", params -> {
            boolean clear = params.has("clear") && params.get("clear").getAsBoolean();
            JsonObject res = new JsonObject();
            res.add("errors", logCapture != null ? logCapture.drain(clear) : new JsonArray());
            return CompletableFuture.completedFuture(res);
        });

        disp.register("system.shutdown", params -> {
            JsonObject res = new JsonObject();
            res.addProperty("ok", true);
            CompletableFuture.runAsync(() -> {
                try {
                    Thread.sleep(50);
                } catch (InterruptedException ignored) {}
                shutdownAction.run();
            });
            return CompletableFuture.completedFuture(res);
        });
    }

    public static synchronized void startRpcServer(RpcDispatcher disp, String role) {
        if (wsServer != null) {
            return;
        }
        dispatcher = disp;
        RpcWebSocketServer srv = new RpcWebSocketServer(configuredPort, configuredToken, disp);
        try {
            int boundPort = srv.start();
            wsServer = srv;
            JsonObject ready = new JsonObject();
            ready.addProperty("role", role);
            ready.addProperty("port", boundPort);
            ready.addProperty("loader", loaderBridge != null ? loaderBridge.loaderName() : "unknown");
            ready.addProperty("mc_version", McVersionAdapter.MC_VERSION);
            String line = READY_MARKER + " " + RpcDispatcher.GSON.toJson(ready);
            System.out.println(line);
            System.out.flush();
            LOGGER.info("{}", line);
        } catch (Throwable t) {
            LOGGER.error("Failed to start mc-test RPC WebSocket server on port {}", configuredPort, t);
            throw new RuntimeException("Failed to bind mc-test RPC server", t);
        }
    }

    public static synchronized void stopRpcServer() {
        RpcWebSocketServer srv = wsServer;
        wsServer = null;
        if (srv != null) {
            srv.stop();
        }
    }
}

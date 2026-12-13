package com.daqem.mctest.rpc;

import com.daqem.mctest.api.RpcHandler;
import com.daqem.mctest.api.RpcRegistry;
import com.google.gson.Gson;
import com.google.gson.GsonBuilder;
import com.google.gson.JsonElement;
import com.google.gson.JsonNull;
import com.google.gson.JsonObject;
import com.google.gson.JsonParser;
import com.google.gson.JsonSyntaxException;

import java.io.PrintWriter;
import java.io.StringWriter;
import java.util.Map;
import java.util.concurrent.CompletableFuture;
import java.util.concurrent.CompletionException;
import java.util.concurrent.ConcurrentHashMap;

public class RpcDispatcher implements RpcRegistry {
    public static final Gson GSON = new GsonBuilder().serializeNulls().create();

    private final Map<String, RpcHandler> handlers = new ConcurrentHashMap<>();

    @Override
    public void register(String name, RpcHandler handler) {
        this.handlers.put(name, handler);
    }

    public RpcRegistry scoped(String prefix) {
        return (name, handler) -> this.handlers.put(prefix + "." + name, handler);
    }

    public CompletableFuture<String> dispatchRaw(String payload) {
        JsonObject req;
        try {
            JsonElement parsed = JsonParser.parseString(payload);
            if (!parsed.isJsonObject()) {
                return CompletableFuture.completedFuture(errorResponse(JsonNull.INSTANCE, RpcError.INVALID_REQUEST, "JSON-RPC payload must be an object", null));
            }
            req = parsed.getAsJsonObject();
        } catch (JsonSyntaxException e) {
            return CompletableFuture.completedFuture(errorResponse(JsonNull.INSTANCE, RpcError.PARSE_ERROR, "Parse error: " + e.getMessage(), null));
        }

        JsonElement id = req.has("id") ? req.get("id") : JsonNull.INSTANCE;
        if (!req.has("method") || !req.get("method").isJsonPrimitive()) {
            return CompletableFuture.completedFuture(errorResponse(id, RpcError.INVALID_REQUEST, "Missing or invalid 'method'", null));
        }
        String method = req.get("method").getAsString();
        JsonObject params = (req.has("params") && req.get("params").isJsonObject())
                ? req.getAsJsonObject("params")
                : new JsonObject();

        RpcHandler handler = this.handlers.get(method);
        if (handler == null) {
            return CompletableFuture.completedFuture(errorResponse(id, RpcError.METHOD_NOT_FOUND, "Method not found: " + method, null));
        }

        CompletableFuture<JsonElement> future;
        try {
            future = handler.handle(params);
            if (future == null) {
                future = CompletableFuture.completedFuture(JsonNull.INSTANCE);
            }
        } catch (Throwable t) {
            return CompletableFuture.completedFuture(errorFromThrowable(id, t));
        }

        return future.handle((result, throwable) -> {
            if (throwable != null) {
                Throwable unwrapped = (throwable instanceof CompletionException && throwable.getCause() != null)
                        ? throwable.getCause()
                        : throwable;
                return errorFromThrowable(id, unwrapped);
            }
            JsonObject resp = new JsonObject();
            resp.addProperty("jsonrpc", "2.0");
            resp.add("id", id);
            resp.add("result", result != null ? result : JsonNull.INSTANCE);
            return GSON.toJson(resp);
        });
    }

    public static String notificationJson(String method, JsonObject params) {
        JsonObject obj = new JsonObject();
        obj.addProperty("jsonrpc", "2.0");
        obj.addProperty("method", method);
        obj.add("params", params != null ? params : new JsonObject());
        return GSON.toJson(obj);
    }

    private static String errorFromThrowable(JsonElement id, Throwable t) {
        int code = (t instanceof RpcError rpcErr) ? rpcErr.code() : RpcError.INTERNAL_ERROR;
        String message = t.getMessage() != null ? t.getMessage() : t.getClass().getName();
        StringWriter sw = new StringWriter();
        t.printStackTrace(new PrintWriter(sw));
        JsonObject data = new JsonObject();
        data.addProperty("exception", t.getClass().getName());
        data.addProperty("stacktrace", sw.toString());
        return errorResponse(id, code, message, data);
    }

    private static String errorResponse(JsonElement id, int code, String message, JsonElement data) {
        JsonObject err = new JsonObject();
        err.addProperty("code", code);
        err.addProperty("message", message);
        if (data != null) {
            err.add("data", data);
        }
        JsonObject resp = new JsonObject();
        resp.addProperty("jsonrpc", "2.0");
        resp.add("id", id != null ? id : JsonNull.INSTANCE);
        resp.add("error", err);
        return GSON.toJson(resp);
    }
}

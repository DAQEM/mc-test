package com.daqem.mctest.api;

import com.google.gson.JsonElement;
import com.google.gson.JsonObject;

import java.util.concurrent.CompletableFuture;

@FunctionalInterface
public interface RpcHandler {
    CompletableFuture<JsonElement> handle(JsonObject params);
}

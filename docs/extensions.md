# `McTestExtension` Java SPI Guide

Mods can optionally expose mod-specific read/write RPC methods inside their `testmod` without adding any dependency to `mc-test-agent` itself.

## 1. Implement `McTestExtension`

Add `mc-test-agent-common` as `compileOnly` in your `testmod-common` subproject and implement `com.daqem.mctest.api.McTestExtension`:

```java
package com.daqem.arc.test;

import com.daqem.mctest.api.McTestExtension;
import com.daqem.mctest.api.RpcRegistry;
import com.google.gson.JsonObject;
import net.minecraft.client.Minecraft;

import java.util.concurrent.CompletableFuture;

public class ArcMcTestExtension implements McTestExtension {
    @Override
    public String namespace() {
        return "arc";
    }

    @Override
    public void registerClientMethods(RpcRegistry registry) {
        registry.register("client_action_holders", params -> {
            CompletableFuture<com.google.gson.JsonElement> future = new CompletableFuture<>();
            Minecraft.getInstance().execute(() -> {
                JsonObject res = new JsonObject();
                res.addProperty("total_actions", 44);
                future.complete(res);
            });
            return future;
        });
    }
}
```

## 2. Register via `ServiceLoader`

Create `src/main/resources/META-INF/services/com.daqem.mctest.api.McTestExtension`:

```text
com.daqem.arc.test.ArcMcTestExtension
```

## 3. Invoke from YAML Scenarios

Registered methods are automatically namespaced under `ext.<namespace>.<method>`:

```yaml
- ext.arc.client_action_holders:
    actor: client.alice
    save_as: holders
- assert:
    expr: "holders.total_actions == 44"
```

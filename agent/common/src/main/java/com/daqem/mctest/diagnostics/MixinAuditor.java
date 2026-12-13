package com.daqem.mctest.diagnostics;

import com.google.gson.JsonObject;
import org.spongepowered.asm.mixin.MixinEnvironment;

import java.io.PrintWriter;
import java.io.StringWriter;

/**
 * Runs {@link MixinEnvironment#audit()} safely and returns a structured JSON result
 * instead of letting MixinError kill the JVM silently.
 */
public final class MixinAuditor {
    private MixinAuditor() {}

    public static JsonObject audit() {
        JsonObject result = new JsonObject();
        try {
            MixinEnvironment.getCurrentEnvironment().audit();
            result.addProperty("ok", true);
        } catch (Throwable t) {
            result.addProperty("ok", false);
            StringWriter sw = new StringWriter();
            t.printStackTrace(new PrintWriter(sw));
            result.addProperty("error", (t.getMessage() != null ? t.getMessage() : t.toString()) + "\n" + sw);
        }
        return result;
    }
}

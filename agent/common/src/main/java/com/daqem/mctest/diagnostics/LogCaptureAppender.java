package com.daqem.mctest.diagnostics;

import com.google.gson.JsonArray;
import com.google.gson.JsonObject;
import org.apache.logging.log4j.Level;
import org.apache.logging.log4j.LogManager;
import org.apache.logging.log4j.core.LogEvent;
import org.apache.logging.log4j.core.LoggerContext;
import org.apache.logging.log4j.core.appender.AbstractAppender;
import org.apache.logging.log4j.core.config.Property;

import java.io.PrintWriter;
import java.io.StringWriter;
import java.util.ArrayList;
import java.util.List;
import java.util.Queue;
import java.util.concurrent.ConcurrentLinkedQueue;
import java.util.function.BiConsumer;

/**
 * Log4j2 appender attached to the root logger that captures ERROR/FATAL log entries
 * and forwards them as JSON-RPC notifications.
 */
public final class LogCaptureAppender extends AbstractAppender {
    private static final int MAX_BUFFERED_ERRORS = 500;
    private static volatile LogCaptureAppender instance;

    private final Queue<JsonObject> captured = new ConcurrentLinkedQueue<>();
    private final BiConsumer<String, JsonObject> notifier;

    private LogCaptureAppender(BiConsumer<String, JsonObject> notifier) {
        super("McTestLogCapture", null, null, true, Property.EMPTY_ARRAY);
        this.notifier = notifier;
    }

    public static synchronized LogCaptureAppender install(BiConsumer<String, JsonObject> notifier) {
        if (instance != null) {
            return instance;
        }
        LogCaptureAppender appender = new LogCaptureAppender(notifier);
        appender.start();
        try {
            LoggerContext ctx = (LoggerContext) LogManager.getContext(false);
            ctx.getConfiguration().addAppender(appender);
            ctx.getConfiguration().getRootLogger().addAppender(appender, Level.ERROR, null);
            ctx.updateLoggers();
        } catch (Throwable ignored) {
            // Non-Log4j2 context fallback: still keep uncaught exception buffer functional
        }
        instance = appender;
        return appender;
    }

    @Override
    public void append(LogEvent event) {
        if (event == null || !event.getLevel().isMoreSpecificThan(Level.ERROR)) {
            return;
        }
        String loggerName = event.getLoggerName() != null ? event.getLoggerName() : "";
        if ("mc-test-agent".equals(loggerName)) {
            return;
        }
        JsonObject err = new JsonObject();
        err.addProperty("level", event.getLevel().name());
        err.addProperty("logger", loggerName);
        err.addProperty("message", event.getMessage() != null ? event.getMessage().getFormattedMessage() : "");
        err.addProperty("thread", event.getThreadName());
        err.addProperty("timestamp_ms", event.getTimeMillis());
        if (event.getThrown() != null) {
            err.addProperty("throwable", formatThrowable(event.getThrown()));
        }
        record(err, "event.log_error");
    }

    public void recordUncaughtException(Thread thread, Throwable throwable) {
        String stack = formatThrowable(throwable);
        JsonObject err = new JsonObject();
        err.addProperty("level", "FATAL");
        err.addProperty("logger", "UncaughtException");
        err.addProperty("message", throwable.getMessage() != null ? throwable.getMessage() : throwable.toString());
        err.addProperty("thread", thread != null ? thread.getName() : "unknown");
        err.addProperty("throwable", stack);
        err.addProperty("timestamp_ms", System.currentTimeMillis());

        JsonObject notif = new JsonObject();
        notif.addProperty("thread", thread != null ? thread.getName() : "unknown");
        notif.addProperty("message", throwable.getMessage() != null ? throwable.getMessage() : throwable.toString());
        notif.addProperty("stacktrace", stack);
        record(err, null);
        if (this.notifier != null) {
            try {
                this.notifier.accept("event.uncaught_exception", notif);
            } catch (Throwable ignored) {}
        }
    }

    private void record(JsonObject err, String eventMethod) {
        while (this.captured.size() >= MAX_BUFFERED_ERRORS) {
            this.captured.poll();
        }
        this.captured.add(err);
        if (eventMethod != null && this.notifier != null) {
            try {
                this.notifier.accept(eventMethod, err);
            } catch (Throwable ignored) {}
        }
    }

    public JsonArray drain(boolean clear) {
        JsonArray arr = new JsonArray();
        if (clear) {
            JsonObject item;
            while ((item = this.captured.poll()) != null) {
                arr.add(item);
            }
        } else {
            List<JsonObject> snapshot = new ArrayList<>(this.captured);
            for (JsonObject item : snapshot) {
                arr.add(item);
            }
        }
        return arr;
    }

    private static String formatThrowable(Throwable t) {
        StringWriter sw = new StringWriter();
        t.printStackTrace(new PrintWriter(sw));
        return sw.toString();
    }
}

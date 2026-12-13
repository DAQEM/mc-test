package com.daqem.mctest.rpc;

import java.util.Iterator;
import java.util.Queue;
import java.util.concurrent.CompletableFuture;
import java.util.concurrent.ConcurrentLinkedQueue;
import java.util.concurrent.atomic.AtomicLong;
import java.util.function.BooleanSupplier;

/**
 * Deterministic tick-barrier and tick-callback scheduler executed on the game thread.
 */
public class TickScheduler {
    private final AtomicLong tickCounter = new AtomicLong(0);
    private final Queue<ScheduledWait> waits = new ConcurrentLinkedQueue<>();
    private final Queue<TickTask> tasks = new ConcurrentLinkedQueue<>();

    public long currentTick() {
        return this.tickCounter.get();
    }

    public CompletableFuture<Long> waitTicks(int ticks) {
        CompletableFuture<Long> future = new CompletableFuture<>();
        if (ticks <= 0) {
            future.complete(this.tickCounter.get());
            return future;
        }
        long target = this.tickCounter.get() + ticks;
        this.waits.add(new ScheduledWait(target, future));
        return future;
    }

    /**
     * Runs {@code task} each tick until it returns {@code true} or {@code maxTicks} elapses.
     */
    public CompletableFuture<Boolean> runUntil(BooleanSupplier condition, int maxTicks, Runnable onComplete) {
        CompletableFuture<Boolean> future = new CompletableFuture<>();
        long deadline = this.tickCounter.get() + Math.max(1, maxTicks);
        this.tasks.add(new TickTask(condition, deadline, onComplete, future));
        return future;
    }

    public void onTick() {
        long now = this.tickCounter.incrementAndGet();

        Iterator<ScheduledWait> waitIt = this.waits.iterator();
        while (waitIt.hasNext()) {
            ScheduledWait w = waitIt.next();
            if (now >= w.targetTick) {
                waitIt.remove();
                w.future.complete(now);
            }
        }

        Iterator<TickTask> taskIt = this.tasks.iterator();
        while (taskIt.hasNext()) {
            TickTask t = taskIt.next();
            try {
                if (t.condition.getAsBoolean()) {
                    taskIt.remove();
                    if (t.onComplete != null) {
                        t.onComplete.run();
                    }
                    t.future.complete(true);
                } else if (now >= t.deadlineTick) {
                    taskIt.remove();
                    if (t.onComplete != null) {
                        t.onComplete.run();
                    }
                    t.future.complete(false);
                }
            } catch (Throwable err) {
                taskIt.remove();
                if (t.onComplete != null) {
                    try {
                        t.onComplete.run();
                    } catch (Throwable ignored) {}
                }
                t.future.completeExceptionally(err);
            }
        }
    }

    public void failAll(String reason) {
        RuntimeException ex = new IllegalStateException(reason);
        ScheduledWait w;
        while ((w = this.waits.poll()) != null) {
            w.future.completeExceptionally(ex);
        }
        TickTask t;
        while ((t = this.tasks.poll()) != null) {
            t.future.completeExceptionally(ex);
        }
    }

    private record ScheduledWait(long targetTick, CompletableFuture<Long> future) {}

    private record TickTask(
            BooleanSupplier condition,
            long deadlineTick,
            Runnable onComplete,
            CompletableFuture<Boolean> future
    ) {}
}

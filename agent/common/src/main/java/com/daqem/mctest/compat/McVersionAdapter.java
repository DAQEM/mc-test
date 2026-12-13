package com.daqem.mctest.compat;

import com.google.gson.JsonElement;
import com.google.gson.JsonObject;
import com.mojang.serialization.DataResult;
import com.mojang.serialization.JsonOps;
import net.minecraft.core.Holder;
import net.minecraft.core.HolderLookup;
import net.minecraft.core.component.DataComponentPatch;
import net.minecraft.core.registries.Registries;
import net.minecraft.nbt.CompoundTag;
import net.minecraft.nbt.NbtOps;
import net.minecraft.resources.Identifier;
import net.minecraft.resources.ResourceKey;
import net.minecraft.server.MinecraftServer;
import net.minecraft.server.level.ServerLevel;
import net.minecraft.server.level.ServerPlayer;
import net.minecraft.util.ProblemReporter;
import net.minecraft.world.clock.ServerClockManager;
import net.minecraft.world.clock.WorldClock;
import net.minecraft.world.entity.Entity;
import net.minecraft.world.entity.Relative;
import net.minecraft.world.item.ItemStack;
import net.minecraft.world.level.Level;
import net.minecraft.world.level.block.entity.BlockEntity;
import net.minecraft.world.level.dimension.DimensionType;
import net.minecraft.world.level.storage.TagValueInput;
import net.minecraft.world.level.storage.TagValueOutput;
import net.minecraft.world.level.storage.ValueInput;

import java.util.Set;

/**
 * Isolates Minecraft 26.3-specific APIs in one adapter to simplify future 26.x upgrades.
 */
public final class McVersionAdapter {
    public static final String MC_VERSION = "26.3";

    private McVersionAdapter() {}

    public static Identifier parseId(String id) {
        return Identifier.parse(id);
    }

    public static ServerLevel resolveLevel(MinecraftServer server, String dimensionId) {
        if (dimensionId == null || dimensionId.isBlank()) {
            return server.overworld();
        }
        ResourceKey<Level> key = ResourceKey.create(Registries.DIMENSION, parseId(dimensionId));
        ServerLevel level = server.getLevel(key);
        if (level == null) {
            throw new IllegalArgumentException("Unknown dimension: " + dimensionId);
        }
        return level;
    }

    public static void setWeather(MinecraftServer server, String weather, int duration) {
        switch (weather.toLowerCase()) {
            case "clear" -> server.setWeatherParameters(duration, 0, false, false);
            case "rain" -> server.setWeatherParameters(0, duration, true, false);
            case "thunder" -> server.setWeatherParameters(0, duration, true, true);
            default -> throw new IllegalArgumentException("Unknown weather: " + weather + " (expected clear|rain|thunder)");
        }
    }

    public static void setTime(MinecraftServer server, ServerLevel level, long ticks) {
        Holder<DimensionType> dimType = level.dimensionTypeRegistration();
        Holder<WorldClock> clock = dimType.value().defaultClock()
                .orElseThrow(() -> new IllegalStateException("Dimension has no default clock: " + dimType.getRegisteredName()));
        ServerClockManager clockManager = server.clockManager();
        clockManager.setTotalTicks(clock, ticks);
    }

    public static void teleportPlayer(ServerPlayer player, ServerLevel targetLevel, double x, double y, double z, float yaw, float pitch) {
        player.teleportTo(targetLevel, x, y, z, Set.of(), yaw, pitch, true);
    }

    public static JsonElement encodeComponentsPatch(ItemStack stack, HolderLookup.Provider registries) {
        DataComponentPatch patch = stack.getComponentsPatch();
        if (patch.isEmpty()) {
            return null;
        }
        DataResult<JsonElement> encoded = DataComponentPatch.CODEC.encodeStart(
                registries.createSerializationContext(JsonOps.INSTANCE),
                patch
        );
        return encoded.result().orElse(null);
    }

    public static void applyComponentsPatch(ItemStack stack, JsonElement json, HolderLookup.Provider registries) {
        if (json == null || json.isJsonNull()) {
            return;
        }
        DataResult<DataComponentPatch> decoded = DataComponentPatch.CODEC.parse(
                registries.createSerializationContext(JsonOps.INSTANCE),
                json
        );
        DataComponentPatch patch = decoded.getOrThrow(err -> new IllegalArgumentException("Invalid components JSON: " + err));
        stack.applyComponents(patch);
    }

    public static JsonElement blockEntityToJson(BlockEntity be, HolderLookup.Provider registries) {
        CompoundTag tag = be.saveWithoutMetadata(registries);
        return NbtOps.INSTANCE.convertTo(JsonOps.INSTANCE, tag);
    }

    public static JsonElement entityNbtToJson(Entity entity, HolderLookup.Provider registries) {
        try (ProblemReporter.ScopedCollector reporter = new ProblemReporter.ScopedCollector(entity.problemPath(), com.daqem.mctest.McTestAgent.LOGGER)) {
            TagValueOutput output = TagValueOutput.createWithContext(reporter, registries);
            entity.saveWithoutId(output);
            CompoundTag tag = output.buildResult();
            return NbtOps.INSTANCE.convertTo(JsonOps.INSTANCE, tag);
        }
    }

    public static void mergeEntityJsonNbt(Entity entity, JsonObject nbtJson, HolderLookup.Provider registries) {
        if (nbtJson == null || nbtJson.isEmpty()) {
            return;
        }
        try (ProblemReporter.ScopedCollector reporter = new ProblemReporter.ScopedCollector(entity.problemPath(), com.daqem.mctest.McTestAgent.LOGGER)) {
            TagValueOutput output = TagValueOutput.createWithContext(reporter, registries);
            entity.saveWithoutId(output);
            CompoundTag existing = output.buildResult();

            net.minecraft.nbt.Tag converted = JsonOps.INSTANCE.convertTo(NbtOps.INSTANCE, nbtJson);
            if (converted instanceof CompoundTag patch) {
                existing.merge(patch);
            }
            ValueInput input = TagValueInput.create(reporter, registries, existing);
            entity.load(input);
        }
    }
}

package com.daqem.mctest.server;

import com.daqem.mctest.compat.McVersionAdapter;
import com.google.gson.JsonArray;
import com.google.gson.JsonElement;
import com.google.gson.JsonObject;
import net.minecraft.advancements.AdvancementHolder;
import net.minecraft.advancements.AdvancementProgress;
import net.minecraft.core.BlockPos;
import net.minecraft.core.HolderLookup;
import net.minecraft.core.registries.BuiltInRegistries;
import net.minecraft.resources.Identifier;
import net.minecraft.server.MinecraftServer;
import net.minecraft.server.level.ServerLevel;
import net.minecraft.server.level.ServerPlayer;
import net.minecraft.world.Container;
import net.minecraft.world.effect.MobEffectInstance;
import net.minecraft.world.entity.Entity;
import net.minecraft.world.entity.EquipmentSlot;
import net.minecraft.world.entity.LivingEntity;
import net.minecraft.world.entity.player.Inventory;
import net.minecraft.world.item.ItemStack;
import net.minecraft.world.level.block.entity.BlockEntity;
import net.minecraft.world.level.block.state.BlockState;
import net.minecraft.world.level.block.state.properties.Property;
import net.minecraft.world.phys.Vec3;

/**
 * Serializes Minecraft server-side world, block, entity, container, and player state to JSON.
 */
public final class ServerSnapshots {
    private static final EquipmentSlot[] ARMOR_SLOTS = {
            EquipmentSlot.FEET,
            EquipmentSlot.LEGS,
            EquipmentSlot.CHEST,
            EquipmentSlot.HEAD
    };

    private ServerSnapshots() {}

    public static JsonObject itemStack(int slot, ItemStack stack, HolderLookup.Provider registries) {
        JsonObject obj = new JsonObject();
        obj.addProperty("slot", slot);
        Identifier itemId = BuiltInRegistries.ITEM.getKey(stack.getItem());
        obj.addProperty("item", itemId.toString());
        obj.addProperty("count", stack.getCount());
        JsonElement components = McVersionAdapter.encodeComponentsPatch(stack, registries);
        if (components != null && !components.isJsonNull()) {
            obj.add("components", components);
        }
        return obj;
    }

    public static JsonObject block(ServerLevel level, BlockPos pos) {
        BlockState state = level.getBlockState(pos);
        JsonObject obj = new JsonObject();
        Identifier blockId = BuiltInRegistries.BLOCK.getKey(state.getBlock());
        obj.addProperty("block", blockId.toString());

        JsonObject props = new JsonObject();
        for (Property<?> property : state.getProperties()) {
            props.addProperty(property.getName(), propertyValueName(state, property));
        }
        obj.add("properties", props);

        BlockEntity be = level.getBlockEntity(pos);
        if (be != null) {
            obj.add("nbt", McVersionAdapter.blockEntityToJson(be, level.registryAccess()));
        }
        return obj;
    }

    @SuppressWarnings({"unchecked", "rawtypes"})
    private static String propertyValueName(BlockState state, Property property) {
        Comparable val = state.getValue(property);
        return property.getName(val);
    }

    public static JsonObject entity(Entity entity, HolderLookup.Provider registries) {
        JsonObject obj = new JsonObject();
        obj.addProperty("uuid", entity.getStringUUID());
        Identifier typeId = BuiltInRegistries.ENTITY_TYPE.getKey(entity.getType());
        obj.addProperty("type", typeId.toString());
        obj.add("pos", vec3(entity.position()));
        obj.add("velocity", vec3(entity.getDeltaMovement()));
        if (entity instanceof LivingEntity living) {
            obj.addProperty("health", living.getHealth());
        }
        obj.add("nbt", McVersionAdapter.entityNbtToJson(entity, registries));
        return obj;
    }

    public static JsonObject container(Container container, HolderLookup.Provider registries) {
        JsonArray slots = new JsonArray();
        for (int i = 0; i < container.getContainerSize(); i++) {
            ItemStack stack = container.getItem(i);
            if (!stack.isEmpty()) {
                slots.add(itemStack(i, stack, registries));
            }
        }
        JsonObject res = new JsonObject();
        res.add("slots", slots);
        return res;
    }

    public static JsonObject player(ServerPlayer player, MinecraftServer server) {
        HolderLookup.Provider registries = server.registryAccess();
        JsonObject obj = new JsonObject();
        obj.addProperty("name", player.getGameProfile().name());
        obj.addProperty("uuid", player.getStringUUID());
        obj.add("pos", vec3(player.position()));
        obj.add("velocity", vec3(player.getDeltaMovement()));
        obj.addProperty("yaw", player.getYRot());
        obj.addProperty("pitch", player.getXRot());
        obj.addProperty("health", player.getHealth());
        obj.addProperty("food", player.getFoodData().getFoodLevel());
        obj.addProperty("xp_level", player.experienceLevel);
        obj.addProperty("xp_total", player.totalExperience);
        obj.addProperty("gamemode", player.gameMode.getGameModeForPlayer().getName());
        obj.addProperty("dimension", player.level().dimension().identifier().toString());

        JsonArray invArr = new JsonArray();
        Inventory inv = player.getInventory();
        for (int i = 0; i < inv.getNonEquipmentItems().size(); i++) {
            ItemStack stack = inv.getNonEquipmentItems().get(i);
            if (!stack.isEmpty()) {
                invArr.add(itemStack(i, stack, registries));
            }
        }
        ItemStack offhand = player.getItemBySlot(EquipmentSlot.OFFHAND);
        if (!offhand.isEmpty()) {
            invArr.add(itemStack(Inventory.SLOT_OFFHAND, offhand, registries));
        }
        obj.add("inventory", invArr);

        JsonArray armorArr = new JsonArray();
        for (int i = 0; i < ARMOR_SLOTS.length; i++) {
            ItemStack armor = player.getItemBySlot(ARMOR_SLOTS[i]);
            if (!armor.isEmpty()) {
                armorArr.add(itemStack(i, armor, registries));
            }
        }
        obj.add("armor", armorArr);

        JsonArray effectsArr = new JsonArray();
        for (MobEffectInstance effect : player.getActiveEffects()) {
            JsonObject e = new JsonObject();
            e.addProperty("id", effect.getEffect().getRegisteredName());
            e.addProperty("amplifier", effect.getAmplifier());
            e.addProperty("duration", effect.getDuration());
            effectsArr.add(e);
        }
        obj.add("effects", effectsArr);

        JsonArray advArr = new JsonArray();
        for (AdvancementHolder holder : server.getAdvancements().getAllAdvancements()) {
            AdvancementProgress progress = player.getAdvancements().getOrStartProgress(holder);
            if (progress.isDone()) {
                advArr.add(holder.id().toString());
            }
        }
        obj.add("advancements", advArr);
        return obj;
    }

    public static JsonArray vec3(Vec3 v) {
        JsonArray arr = new JsonArray();
        arr.add(v.x);
        arr.add(v.y);
        arr.add(v.z);
        return arr;
    }
}

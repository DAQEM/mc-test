package com.daqem.mctest.mixin;

import com.daqem.mctest.McTestAgent;
import net.minecraft.network.Connection;
import net.minecraft.server.level.ServerPlayer;
import net.minecraft.server.network.CommonListenerCookie;
import net.minecraft.server.players.PlayerList;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;

@Mixin(PlayerList.class)
public abstract class PlayerListMixin {
    @Inject(method = "placeNewPlayer", at = @At("TAIL"))
    private void mctest$onPlayerJoined(Connection connection, ServerPlayer player, CommonListenerCookie cookie, CallbackInfo ci) {
        McTestAgent.onPlayerJoined(player);
    }

    @Inject(method = "remove", at = @At("HEAD"))
    private void mctest$onPlayerLeft(ServerPlayer player, CallbackInfo ci) {
        McTestAgent.onPlayerLeft(player);
    }
}

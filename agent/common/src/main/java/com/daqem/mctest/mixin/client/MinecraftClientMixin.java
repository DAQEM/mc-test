package com.daqem.mctest.mixin.client;

import com.daqem.mctest.client.ClientBootstrap;
import net.minecraft.client.Minecraft;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;

@Mixin(Minecraft.class)
public abstract class MinecraftClientMixin {
    @Inject(method = "tick", at = @At("TAIL"))
    private void mctest$onClientTick(CallbackInfo ci) {
        ClientBootstrap.onClientTick((Minecraft) (Object) this);
    }

    @Inject(method = "stop", at = @At("HEAD"))
    private void mctest$onClientStop(CallbackInfo ci) {
        ClientBootstrap.onClientStopping();
    }
}

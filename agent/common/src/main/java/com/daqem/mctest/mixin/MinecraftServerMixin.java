package com.daqem.mctest.mixin;

import com.daqem.mctest.McTestAgent;
import net.minecraft.server.MinecraftServer;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;

import java.util.function.BooleanSupplier;

@Mixin(MinecraftServer.class)
public abstract class MinecraftServerMixin {
    @Inject(method = "tickServer", at = @At("TAIL"))
    private void mctest$onServerTick(BooleanSupplier haveTime, CallbackInfo ci) {
        McTestAgent.onServerTick((MinecraftServer) (Object) this);
    }

    @Inject(method = "stopServer", at = @At("HEAD"))
    private void mctest$onServerStopping(CallbackInfo ci) {
        McTestAgent.onServerStopping((MinecraftServer) (Object) this);
    }
}

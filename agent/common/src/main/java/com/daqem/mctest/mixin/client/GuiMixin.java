package com.daqem.mctest.mixin.client;

import com.daqem.mctest.client.ClientBootstrap;
import net.minecraft.client.gui.Gui;
import net.minecraft.client.gui.screens.Screen;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.Shadow;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;

@Mixin(Gui.class)
public abstract class GuiMixin {
    @Shadow
    public abstract Screen screen();

    @Inject(method = "setScreen", at = @At("TAIL"))
    private void mctest$onSetScreen(Screen screen, CallbackInfo ci) {
        ClientBootstrap.onScreenChanged(this.screen());
    }
}

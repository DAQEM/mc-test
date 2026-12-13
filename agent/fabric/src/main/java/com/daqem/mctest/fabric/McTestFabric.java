package com.daqem.mctest.fabric;

import com.daqem.mctest.LoaderBridge;
import com.daqem.mctest.McTestAgent;
import net.fabricmc.api.ModInitializer;
import net.fabricmc.loader.api.FabricLoader;
import net.fabricmc.loader.api.ModContainer;

import java.util.List;

public class McTestFabric implements ModInitializer {
    @Override
    public void onInitialize() {
        McTestAgent.init(new LoaderBridge() {
            @Override
            public String loaderName() {
                return "fabric";
            }

            @Override
            public List<ModDescriptor> loadedMods() {
                return FabricLoader.getInstance().getAllMods().stream()
                        .map(ModContainer::getMetadata)
                        .map(meta -> new ModDescriptor(meta.getId(), meta.getVersion().getFriendlyString()))
                        .toList();
            }
        });
    }
}

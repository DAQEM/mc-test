package com.daqem.mctest.neoforge;

import com.daqem.mctest.LoaderBridge;
import com.daqem.mctest.McTestAgent;
import net.neoforged.fml.ModList;
import net.neoforged.fml.common.Mod;

import java.util.List;

@Mod(McTestAgent.MOD_ID)
public class McTestNeoForge {
    public McTestNeoForge() {
        McTestAgent.init(new LoaderBridge() {
            @Override
            public String loaderName() {
                return "neoforge";
            }

            @Override
            public List<ModDescriptor> loadedMods() {
                return ModList.get().getMods().stream()
                        .map(info -> new ModDescriptor(info.getModId(), info.getVersion().toString()))
                        .toList();
            }
        });
    }
}

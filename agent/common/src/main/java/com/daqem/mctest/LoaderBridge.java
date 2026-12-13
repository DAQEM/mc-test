package com.daqem.mctest;

import java.util.List;

public interface LoaderBridge {
    record ModDescriptor(String id, String version) {}

    String loaderName();

    List<ModDescriptor> loadedMods();
}

package com.daqem.mctest.api;

/**
 * Optional ServiceLoader SPI allowing mod testmods to expose mod-specific read/write
 * RPC hooks under {@code ext.<namespace>.<method>}.
 *
 * Register implementations in {@code META-INF/services/com.daqem.mctest.api.McTestExtension}.
 */
public interface McTestExtension {
    String namespace();

    default void registerServerMethods(RpcRegistry registry) {}

    default void registerClientMethods(RpcRegistry registry) {}
}

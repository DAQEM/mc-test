package com.daqem.mctest.api;

public interface RpcRegistry {
    /**
     * Register an RPC method handler. Inside {@link McTestExtension}, the method name
     * is automatically prefixed with {@code ext.<namespace>.}.
     */
    void register(String name, RpcHandler handler);
}

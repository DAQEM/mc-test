package com.daqem.mctest.rpc;

public class RpcError extends RuntimeException {
    public static final int PARSE_ERROR = -32700;
    public static final int INVALID_REQUEST = -32600;
    public static final int METHOD_NOT_FOUND = -32601;
    public static final int INVALID_PARAMS = -32602;
    public static final int INTERNAL_ERROR = -32603;
    public static final int UNAUTHORIZED = -32001;
    public static final int GAME_STATE_ERROR = -32010;
    public static final int TIMEOUT_ERROR = -32011;
    public static final int MIXIN_AUDIT_ERROR = -32012;

    private final int code;

    public RpcError(int code, String message) {
        super(message);
        this.code = code;
    }

    public RpcError(int code, String message, Throwable cause) {
        super(message, cause);
        this.code = code;
    }

    public int code() {
        return this.code;
    }
}

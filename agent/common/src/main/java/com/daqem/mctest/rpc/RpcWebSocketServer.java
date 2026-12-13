package com.daqem.mctest.rpc;

import com.daqem.mctest.McTestAgent;
import com.google.gson.JsonObject;
import io.netty.bootstrap.ServerBootstrap;
import io.netty.buffer.Unpooled;
import io.netty.channel.Channel;
import io.netty.channel.ChannelFutureListener;
import io.netty.channel.ChannelHandlerContext;
import io.netty.channel.ChannelInitializer;
import io.netty.channel.EventLoopGroup;
import io.netty.channel.SimpleChannelInboundHandler;
import io.netty.channel.group.ChannelGroup;
import io.netty.channel.group.DefaultChannelGroup;
import io.netty.channel.nio.NioEventLoopGroup;
import io.netty.channel.socket.SocketChannel;
import io.netty.channel.socket.nio.NioServerSocketChannel;
import io.netty.handler.codec.http.DefaultFullHttpResponse;
import io.netty.handler.codec.http.FullHttpRequest;
import io.netty.handler.codec.http.FullHttpResponse;
import io.netty.handler.codec.http.HttpHeaderNames;
import io.netty.handler.codec.http.HttpObjectAggregator;
import io.netty.handler.codec.http.HttpResponseStatus;
import io.netty.handler.codec.http.HttpServerCodec;
import io.netty.handler.codec.http.HttpVersion;
import io.netty.handler.codec.http.QueryStringDecoder;
import io.netty.handler.codec.http.websocketx.TextWebSocketFrame;
import io.netty.handler.codec.http.websocketx.WebSocketServerProtocolHandler;
import io.netty.util.CharsetUtil;
import io.netty.util.concurrent.GlobalEventExecutor;

import java.net.InetSocketAddress;
import java.nio.charset.StandardCharsets;
import java.security.MessageDigest;
import java.util.List;

/**
 * Localhost-only Netty WebSocket JSON-RPC 2.0 server with bearer/query token auth.
 * Uses only Netty + Gson already present on Minecraft's runtime classpath.
 */
public class RpcWebSocketServer {
    private static final String WS_PATH = "/rpc";

    private final int requestedPort;
    private final String token;
    private final RpcDispatcher dispatcher;
    private final ChannelGroup clients = new DefaultChannelGroup(GlobalEventExecutor.INSTANCE);

    private EventLoopGroup bossGroup;
    private EventLoopGroup workerGroup;
    private Channel serverChannel;
    private int boundPort;

    public RpcWebSocketServer(int requestedPort, String token, RpcDispatcher dispatcher) {
        this.requestedPort = requestedPort;
        this.token = token != null ? token : "";
        this.dispatcher = dispatcher;
    }

    public int start() throws InterruptedException {
        this.bossGroup = new NioEventLoopGroup(1, r -> {
            Thread t = new Thread(r, "mc-test-rpc-boss");
            t.setDaemon(true);
            return t;
        });
        this.workerGroup = new NioEventLoopGroup(2, r -> {
            Thread t = new Thread(r, "mc-test-rpc-worker");
            t.setDaemon(true);
            return t;
        });

        ServerBootstrap bootstrap = new ServerBootstrap()
                .group(this.bossGroup, this.workerGroup)
                .channel(NioServerSocketChannel.class)
                .childHandler(new ChannelInitializer<SocketChannel>() {
                    @Override
                    protected void initChannel(SocketChannel ch) {
                        ch.pipeline()
                                .addLast(new HttpServerCodec())
                                .addLast(new HttpObjectAggregator(16 * 1024 * 1024))
                                .addLast(new TokenAuthHandler(token))
                                .addLast(new WebSocketServerProtocolHandler(WS_PATH, null, true, 16 * 1024 * 1024, false, true))
                                .addLast(new JsonRpcFrameHandler(dispatcher, clients));
                    }
                });

        this.serverChannel = bootstrap.bind("127.0.0.1", this.requestedPort).sync().channel();
        this.boundPort = ((InetSocketAddress) this.serverChannel.localAddress()).getPort();
        return this.boundPort;
    }

    public int boundPort() {
        return this.boundPort;
    }

    public void broadcastNotification(String method, JsonObject params) {
        if (this.clients.isEmpty()) {
            return;
        }
        String json = RpcDispatcher.notificationJson(method, params);
        this.clients.writeAndFlush(new TextWebSocketFrame(json));
    }

    public void stop() {
        try {
            this.clients.close().awaitUninterruptibly(2000);
        } catch (Throwable ignored) {}
        try {
            if (this.serverChannel != null) {
                this.serverChannel.close().awaitUninterruptibly(2000);
            }
        } catch (Throwable ignored) {}
        if (this.bossGroup != null) {
            this.bossGroup.shutdownGracefully();
        }
        if (this.workerGroup != null) {
            this.workerGroup.shutdownGracefully();
        }
    }

    private static final class TokenAuthHandler extends SimpleChannelInboundHandler<FullHttpRequest> {
        private final String expectedToken;

        private TokenAuthHandler(String expectedToken) {
            super(false);
            this.expectedToken = expectedToken;
        }

        @Override
        protected void channelRead0(ChannelHandlerContext ctx, FullHttpRequest req) {
            if (!this.expectedToken.isEmpty()) {
                String provided = extractToken(req);
                if (provided == null || !MessageDigest.isEqual(
                        this.expectedToken.getBytes(StandardCharsets.UTF_8),
                        provided.getBytes(StandardCharsets.UTF_8))) {
                    FullHttpResponse resp = new DefaultFullHttpResponse(
                            HttpVersion.HTTP_1_1,
                            HttpResponseStatus.UNAUTHORIZED,
                            Unpooled.copiedBuffer("Unauthorized", CharsetUtil.UTF_8)
                    );
                    resp.headers().set(HttpHeaderNames.CONTENT_LENGTH, resp.content().readableBytes());
                    req.release();
                    ctx.writeAndFlush(resp).addListener(ChannelFutureListener.CLOSE);
                    return;
                }
            }
            // Rewrite URI to strip query string if present so WebSocketServerProtocolHandler matches /rpc cleanly
            QueryStringDecoder qsd = new QueryStringDecoder(req.uri());
            if (!WS_PATH.equals(qsd.path())) {
                FullHttpResponse resp = new DefaultFullHttpResponse(
                        HttpVersion.HTTP_1_1,
                        HttpResponseStatus.NOT_FOUND,
                        Unpooled.copiedBuffer("Not Found", CharsetUtil.UTF_8)
                );
                resp.headers().set(HttpHeaderNames.CONTENT_LENGTH, resp.content().readableBytes());
                req.release();
                ctx.writeAndFlush(resp).addListener(ChannelFutureListener.CLOSE);
                return;
            }
            ctx.fireChannelRead(req);
        }

        private static String extractToken(FullHttpRequest req) {
            String auth = req.headers().get(HttpHeaderNames.AUTHORIZATION);
            if (auth != null && auth.startsWith("Bearer ")) {
                return auth.substring("Bearer ".length()).trim();
            }
            QueryStringDecoder decoder = new QueryStringDecoder(req.uri());
            List<String> values = decoder.parameters().get("token");
            if (values != null && !values.isEmpty()) {
                return values.get(0);
            }
            return null;
        }
    }

    private static final class JsonRpcFrameHandler extends SimpleChannelInboundHandler<TextWebSocketFrame> {
        private final RpcDispatcher dispatcher;
        private final ChannelGroup clients;

        private JsonRpcFrameHandler(RpcDispatcher dispatcher, ChannelGroup clients) {
            this.dispatcher = dispatcher;
            this.clients = clients;
        }

        @Override
        public void userEventTriggered(ChannelHandlerContext ctx, Object evt) throws Exception {
            if (evt instanceof WebSocketServerProtocolHandler.HandshakeComplete) {
                this.clients.add(ctx.channel());
            }
            super.userEventTriggered(ctx, evt);
        }

        @Override
        protected void channelRead0(ChannelHandlerContext ctx, TextWebSocketFrame frame) {
            String text = frame.text();
            this.dispatcher.dispatchRaw(text).whenComplete((response, err) -> {
                if (response != null && ctx.channel().isActive()) {
                    ctx.channel().writeAndFlush(new TextWebSocketFrame(response));
                }
            });
        }

        @Override
        public void exceptionCaught(ChannelHandlerContext ctx, Throwable cause) {
            McTestAgent.LOGGER.warn("WebSocket RPC channel error: {}", cause.toString());
            ctx.close();
        }
    }
}

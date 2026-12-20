'use strict';

// Keep mod callbacks in their original JS context. Rust owns handshake buffering,
// stream encryption and packet framing, and returns before any callback runs.
module.exports = function installNativeConnection(profileRoot, nativeBinary) {
    const path = require('path');
    const net = require('net');
    const binding = { exports: {} };
    process.dlopen(binding, nativeBinary);
    const { NativeSession } = binding.exports;
    const packageRoot = path.join(profileRoot, 'node_modules', 'tera-network-proxy');
    const network = require(packageRoot);
    const originalConnection = network.Connection;
    const originalRealClient = network.RealClient;
    const Dispatch = require(path.join(packageRoot, 'lib', 'connection', 'dispatch'));
    const { PacketIntegrity } = require(path.join(packageRoot, 'lib', 'connection', 'integrity'));
    function initializeDispatch(connection, noIntegrity) {
        connection.dispatch = new Dispatch(connection);
        connection.integrity = null;
        if (!noIntegrity) {
            if (connection.metadata.majorPatchVersion >= 100) {
                connection.dispatch.hook(null, 'S_LOGIN_ACCOUNT_INFO', 3,
                    {order:-Infinity,filter:{incoming:true}},
                    event => { connection.integrity = new PacketIntegrity(event.antiCheatChecksumSeed); });
            } else if (connection.metadata.majorPatchVersion >= 92) connection.integrity = new PacketIntegrity(null);
        }
    }

    class RustConnection {
        constructor(metadata, clientInterfaceConnection, noIntegrity = false) {
            if (metadata.platform !== 'pc') return new originalConnection(metadata, clientInterfaceConnection, noIntegrity);
            this.metadata = metadata;
            this.clientInterfaceConnection = clientInterfaceConnection;
            this.client = null;
            this.serverConnection = null;
            this.nativeWire = new NativeSession(metadata.protocolVersion, metadata.majorPatchVersion);
            this.phase = -1;
            this.closed = false;
            initializeDispatch(this, noIntegrity);
        }

        get state() { return this.closed ? 3 : this.phase; }

        connect(client, options) {
            this.client = client;
            const server = this.serverConnection = net.connect(options);
            server.setNoDelay(true);
            server.on('connect', () => {
                if (this.client) this.client.onConnect(server);
                else this.close();
            });
            server.on('data', data => this.receive(true, data));
            server.on('drain', () => {
                if (this.client && this.client.socket) this.client.socket.resume();
            });
            server.on('error', () => this.close());
            server.on('close', () => this.close());
            return server;
        }

        receive(incoming, data) {
            if (this.closed) return;
            try {
                if (this.phase===2) {
                    const packets=this.nativeWire.receivePackets(incoming,data);
                    if (Buffer.isBuffer(packets)) this.handlePacket(incoming,packets);
                    else {
                        for (const packet of packets) {
                            if (this.closed) break;
                            this.handlePacket(incoming,packet);
                        }
                    }
                    return;
                }
                const actions = incoming ? this.nativeWire.receiveServer(data) : this.nativeWire.receiveClient(data);
                this.phase = this.nativeWire.state;
                for (const action of actions) {
                    if (this.closed) break;
                    if (action.handshake) {
                        if (action.incoming) this.client.onData(action.data);
                        else this.writeServer(action.data);
                        continue;
                    }
                    const result = this.dispatch.handle(action.data, action.incoming, false);
                    if (result) {
                        if (action.incoming) this.sendClient(result);
                        else this.sendServer(result);
                    }
                }
            } catch (error) {
                console.error('[rust connection]', error.stack || error);
                this.close();
            }
        }

        handlePacket(incoming,packet) {
            const result=this.dispatch.handle(packet,incoming,false);
            if (result) {
                if (incoming) this.sendClient(result);
                else this.sendServer(result);
            }
        }

        setClientKey(key) {
            if (key.length !== 128 || (this.state !== 0 && this.state !== 1)) throw Error('Invalid client handshake key');
            this.receive(false, key);
        }

        sendClient(data) {
            if (this.closed || !this.client) return;
            this.client.onData(this.state === 2 ? this.nativeWire.encode(true, data) : data);
        }

        sendServer(data) {
            if (this.closed || !this.serverConnection || this.serverConnection.destroyed) return;
            if (this.state === 2) {
                if (this.integrity && this.dispatch.protocolMap.padding[data.readUInt16LE(2)]) {
                    this.integrity.apply(data, data.readUInt16LE(2));
                }
                data = this.nativeWire.encode(false, data);
            }
            this.writeServer(data);
        }

        writeServer(data) {
            const server = this.serverConnection;
            if (server && !server.destroyed && !server.write(data) && this.client && this.client.socket) {
                this.client.socket.pause();
            }
        }

        close() {
            if (this.closed) return;
            this.closed = true;
            const client = this.client;
            this.client = null;
            if (this.serverConnection) {
                this.serverConnection.end();
                this.serverConnection.unref();
                this.serverConnection = null;
            }
            if (client) client.close();
            if (this.dispatch) this.dispatch.destructor();
            this.dispatch = null;
            this.nativeWire = null;
            this.integrity = null;
        }
    }

    class RustRealClient {
        constructor(connection, socket) {
            if (!connection.nativeWire) return new originalRealClient(connection, socket);
            this.connection = connection;
            this.socket = socket;
            socket.on('data', data => { if (this.connection) this.connection.receive(false, data); });
            socket.on('drain', () => {
                if (this.connection && this.connection.serverConnection) this.connection.serverConnection.resume();
            });
            socket.on('close', () => this.close());
            socket.on('error', () => this.close());
        }

        onConnect() {}

        onData(data) {
            if (this.socket && !this.socket.destroyed && !this.socket.write(data) &&
                this.connection && this.connection.serverConnection) {
                this.connection.serverConnection.pause();
            }
        }

        close() {
            const connection = this.connection;
            this.connection = null;
            if (this.socket) {this.socket.end();this.socket.unref();}
            this.socket = null;
            if (connection) connection.close();
        }
    }

    class RustTcpConnection {
        constructor(metadata, clientInterfaceConnection, listener, id, target) {
            this.metadata = metadata;
            this.clientInterfaceConnection = clientInterfaceConnection;
            this.listener = listener;
            this.id = id;
            this.state = -1;
            this.outbound = null;
            this.serverConnection = new (require('events').EventEmitter)();
            this.serverConnection.remoteAddress = target;
            initializeDispatch(this, false);
        }
        queue(incoming,data) {
            if (this.outbound) this.outbound.push({incoming,data:Buffer.from(data)});
            else this.listener.send(this.id,incoming,data);
        }
        sendClient(data) { if (this.state !== 3) this.queue(true, data); }
        sendServer(data) {
            if (this.state === 3) return;
            if (this.state === 2 && this.integrity && this.dispatch.protocolMap.padding[data.readUInt16LE(2)]) {
                this.integrity.apply(data, data.readUInt16LE(2));
            }
            this.queue(false, data);
        }
        close() {
            if (this.state === 3) return;
            if (this.outbound && this.outbound.length) {
                this.listener.sendBatch(this.id,this.outbound);
                this.outbound = null;
            }
            this.state = 3;
            this.listener.closeConnection(this.id);
        }
        dispose() {
            this.state = 3;
            if (this.dispatch) this.dispatch.destructor();
            this.dispatch = null;
            this.integrity = null;
            this.serverConnection.emit('close');
        }
    }

    function installRuntime(proxy, changed = () => {}) {
        const manager = proxy.connectionManager;
        const originalRedirect = proxy.redirect && proxy.redirect.bind(proxy);
        manager.hasActiveConnections = false;
        proxy.redirect = function(name, target, targetPort, metadata, client) {
            if (metadata.platform !== 'pc') return originalRedirect(name, target, targetPort, metadata, client);
            const key = `${metadata.platform}-${metadata.publisher}-${metadata.environment}-${metadata.majorPatchVersion}.${metadata.minorPatchVersion}-${metadata.serverId}-${target}:${targetPort}`;
            const cached = client.proxyServers.get(key);
            if (cached) return cached.address();
            const connections = new Map();
            const port = proxy.listenPort === 0 ? 0 : proxy.listenPort++;
            const listener = new binding.exports.NativeListener(proxy.listenIp, port, target, targetPort,
                metadata.protocolVersion, metadata.majorPatchVersion, (error, event) => {
                if (error) { console.error('[rust TCP]', error); return; }
                let connection = connections.get(event.connectionId);
                try {
                    if (event.kind === 'open') {
                        if (!proxy.modManager) { listener.closeConnection(event.connectionId); return; }
                        connection = new RustTcpConnection(metadata, client, listener, event.connectionId, target);
                        connection.outbound = [];
                        connections.set(event.connectionId, connection);
                        proxy.modManager.loadAllNetwork(connection.dispatch);
                        manager.activeConnections.add(connection);
                        manager.hasActiveConnections = true;
                        changed(manager.activeConnections.size);
                    } else if (event.kind === 'close') {
                        if (connection) {
                            if (proxy.modManager) proxy.modManager.unloadAllNetwork(connection.dispatch);
                            connection.dispose();
                            connections.delete(event.connectionId);
                            manager.activeConnections.delete(connection);
                        }
                        manager.hasActiveConnections = manager.activeConnections.size > 0;
                        changed(manager.activeConnections.size);
                        if (event.error && event.error !== 'Connection closed') console.warn('[rust TCP]', event.error);
                    } else if (connection && connection.dispatch && connection.state !== 3) {
                        connection.outbound = [];
                        connection.state = event.state;
                        for (const packet of event.packets) {
                            if (!connection.dispatch || connection.state === 3) break;
                            const result = connection.dispatch.handle(packet.data, packet.incoming, false);
                            if (result) {
                                if (packet.incoming) connection.sendClient(result);
                                else connection.sendServer(result);
                            }
                        }
                    }
                } catch (error) {
                    console.error('[rust TCP]', error.stack || error);
                    if (connection) connection.close();
                } finally {
                    if (connection && connection.outbound) {
                        const batch = connection.outbound;
                        connection.outbound = null;
                        if (connection.state !== 3 && batch.length) {
                            try { listener.sendBatch(connection.id,batch); }
                            catch (error) { console.error('[rust TCP]',error); connection.close(); }
                        }
                    }
                }
            });
            const server = {
                address: () => ({ip:proxy.listenIp,address:proxy.listenIp,port:listener.port}),
                close: () => {
                    for (const connection of connections.values()) {
                        if (connection.dispatch && proxy.modManager) proxy.modManager.unloadAllNetwork(connection.dispatch);
                        connection.close();
                        connection.dispose();
                        manager.activeConnections.delete(connection);
                    }
                    connections.clear();
                    listener.stop();
                }
            };
            client.proxyServers.set(key, server);
            return server.address();
        };
    }

    network.Connection = RustConnection;
    network.RealClient = RustRealClient;
    return { NativeSession, Connection: RustConnection, RealClient: RustRealClient, installRuntime };
};

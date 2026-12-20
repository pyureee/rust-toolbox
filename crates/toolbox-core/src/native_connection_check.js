'use strict';
const fs = require('fs');
const path = require('path');
const net = require('net');
const { once, EventEmitter } = require('events');
const profile = path.resolve(__dirname, '..');
const output = path.join(__dirname, 'native-connection-output.json');
global.TeraProxy = { DevMode: false, GUIMode: false, IsAdmin: false };
const network = require(path.join(profile, 'node_modules', 'tera-network-proxy'));
const original = { Connection: network.Connection, RealClient: network.RealClient };
const native = require('./native-connection.js')(profile, process.env.TTB_NATIVE_CONNECTION);
const Session = require(path.join(profile, 'node_modules', 'tera-network-proxy/lib/connection/encryption'));
const PacketBuffer = require(path.join(profile, 'node_modules', 'tera-network-proxy/lib/packetBuffer'));
const Protocol = require(path.join(profile, 'node_modules', 'tera-data-parser')).protocol;
const bundle = JSON.parse(fs.readFileSync(path.join(profile, 'data/data.json')));
const map = bundle.maps['376012'];
const template = {name: new Map(Object.entries(map)), code: new Map(Object.entries(map).map(([n,c]) => [c,n])), padding: []};
const protocol = new Protocol(100, 2, template);
protocol.load(path.join(profile, 'data'));
const raw = (name, version, data) => protocol.write(protocol.resolveIdentifier(name, version), data);
const loginKeys = {client: [Buffer.alloc(128, 0x11), Buffer.alloc(128, 0x22)],
                   server: [Buffer.alloc(128, 0x33), Buffer.alloc(128, 0x44)]};
const delay = ms => new Promise(resolve => setTimeout(resolve, ms));

async function exercise(classes) {
    const count = classes.stress ? 1024 : 1;
    const sockets = new Set();
    const servers = [];
    const trace = [];
    const serverPackets = [];
    const clientPackets = [];
    const errors = [];
    const latencySamples=[];
    let sentAt;
    let connection;
    let manager;
    let previousCamera;
    let nativeServer;
    function track(socket) { sockets.add(socket); socket.setNoDelay(true); socket.on('error', e => errors.push(e.message)); return socket; }
    const newSession = () => {
        const session = new Session(376012, 100);
        session.clientKeys = loginKeys.client.map(b => Buffer.from(b));
        session.serverKeys = loginKeys.server.map(b => Buffer.from(b));
        session.init();
        return session;
    };
    async function listen(server) {
        servers.push(server);
        server.listen(0, '127.0.0.1');
        await once(server, 'listening');
        return server.address().port;
    }
    try {
        const remotePort = await listen(net.createServer(socket => {
            track(socket);
            const session = newSession();
            const frames = new PacketBuffer();
            let phase = 0, pending = Buffer.alloc(0);
            socket.write(Buffer.from([1, 0, 0, 0]));
            socket.on('data', bytes => {
                pending = Buffer.concat([pending, bytes]);
                while (phase < 2 && pending.length >= 128) {
                    const key = pending.subarray(0, 128);
                    if (!key.equals(loginKeys.client[phase])) errors.push('Server received a different client key');
                    pending = pending.subarray(128);
                    socket.write(loginKeys.server[phase]);
                    phase++;
                    if (phase === 2 && !classes.latency) setTimeout(() => {
                        if (!socket.destroyed) {
                            const ping = raw('S_PING', 1, {});
                            session.applyFromServer(ping);
                            socket.write(ping);
                        }
                    }, 20);
                }
                if (phase === 2 && pending.length) {
                    session.applyFromClient(pending);
                    frames.write(pending);
                    pending = Buffer.alloc(0);
                    let packet;
                    while ((packet = frames.read()) != null) {
                        serverPackets.push(packet.toString('hex'));
                        if (classes.latency) {
                            const reply=raw('S_PING',1,{});
                            session.applyFromServer(reply);
                            socket.write(reply);
                        }
                    }
                }
            });
        }));

        const { InitializeDefaultInstance } = require(path.join(profile, 'node_modules/tera-toolbox-mui'));
        InitializeDefaultInstance('en');
        const ModManager = require(path.join(profile, 'bin/mod-manager'));
        const { listModuleInfos } = require(path.join(profile, 'node_modules/tera-mod-management'));
        const names = ['command', 'tera-game-state', 'library', 'camera-control'];
        if (!classes.supervised) {
            manager = new ModManager(path.join(profile, 'mods'));
            for (const info of listModuleInfos(path.join(profile, 'mods'))) {
                if (names.includes(info.name)) manager.installedMods.set(info.name, info);
            }
            for (const name of names) {
                if (!manager.load(name, false)) throw Error('Could not load ' + name);
            }
        }
        const clientInfo = new EventEmitter();
        clientInfo.info = {arch:'x64', publisher:'eme', platform:'pc', environment:'live', language:'usa', majorPatchVersion:100, minorPatchVersion:2, path:profile};
        clientInfo.queryData = async () => [];
        clientInfo.configureCameraShake = () => {};
        if (manager) {
            manager.loadAllClient(clientInfo);
            previousCamera = {...manager.get('camera-control').settings};
        }
        const metadata = {publisher:'eme', platform:'pc', environment:'live', language:'usa',
                majorPatchVersion:100, minorPatchVersion:2, protocolVersion:376012,
                maps:{protocol:map, sysmsg:{}}, dataFolder:path.join(profile,'data'),
                serverId:1, serverList:{1:{name:'Fixture',ip:'127.0.0.1',port:remotePort}}};
        function installHooks() {
                const dispatch = connection.dispatch;
                if (classes.latency) {
                    dispatch.hook('fixture','*','raw',{order:-50000,filter:{fake:null}},()=>{});
                    return;
                }
                dispatch.hook('fixture', '*', 'raw', {order:-50000,filter:{fake:null}}, (code, data, incoming, fake) => {
                    trace.push([code,incoming,fake]);
                });
                dispatch.hook('fixture', 'S_PING', 1, {}, () => {
                    dispatch.write(true, 'C_PONG', 1, {});
                });
                dispatch.hook('fixture', 'C_CHAT', 1, {}, event => {
                    event.message = 'modified fixture';
                    dispatch.write(false, 'S_PING', 1, {});
                    return true;
                });
                dispatch.hook('fixture', 'C_PONG', 1, {filter:{fake:false}}, () => false);
                const command = manager.get('command').getNetworkInstance(dispatch).instance;
                const camera = manager.get('camera-control').networkInstances.get(dispatch);
                if (camera.command.base !== command.base) errors.push('Shared command base differs');
        }
        let proxyPort;
        if (classes.supervised) {
            const ci = track(net.connect({host:'127.0.0.10',port:Number(process.env.TTB_FIXTURE_INTERFACE_PORT)}));
            const send = (command,data) => ci.write(JSON.stringify({command,data})+'\0');
            const sls = new Promise((resolve,reject) => {
                let pending = '';
                ci.on('error',reject);
                ci.on('data', bytes => {
                    pending += bytes.toString('utf8');
                    let end;
                    while ((end=pending.indexOf('\0')) >= 0) {
                        const message = JSON.parse(pending.slice(0,end));
                        pending = pending.slice(end+1);
                        if (message.command === 'dcquery') send('dcresult',{id:message.data.id,success:true,data:[]});
                        if (message.command === 'sls') resolve(message.data);
                    }
                });
            });
            await once(ci,'connect');
            send('info',{pid:process.pid,arch:'x64',language:'usa',majorPatchVersion:100,minorPatchVersion:2,
                just_started:false,path:profile});
            send('ready',{protocolVersion:376012,protocol:{},sysmsg:{}});
            send('get_sls',{servers:[{id:1,name:'Fixture',category:1,ip:'127.0.0.1',port:remotePort}]});
            const list = await Promise.race([sls,delay(4000).then(()=>{throw Error('Client interface did not return a server list')})]);
            const entry = list.servers.find(s => s.ip === '127.0.0.20');
            if (!entry) throw Error('Client interface did not provide the Rust listener');
            proxyPort = entry.port;
        } else if (classes.transport) {
            const shim = {modManager:manager,connectionManager:{activeConnections:new Set()},
                listenIp:'127.0.0.1',listenPort:0};
            clientInfo.proxyServers = new Map();
            native.installRuntime(shim, count => {
                if (count && !connection) {
                    connection = [...shim.connectionManager.activeConnections][0];
                    installHooks();
                }
            });
            proxyPort = shim.redirect('Fixture','127.0.0.1',remotePort,metadata,clientInfo).port;
            nativeServer = [...clientInfo.proxyServers.values()][0];
        } else {
            proxyPort = await listen(net.createServer(socket => {
                track(socket);
                connection = new classes.Connection(metadata, clientInfo);
                const client = new classes.RealClient(connection, socket);
                const server = track(connection.connect(client, {host:'127.0.0.1',port:remotePort}));
                server.on('connect', () => {
                    manager.loadAllNetwork(connection.dispatch);
                    installHooks();
                });
            }));
        }
        const client = track(net.connect({host:classes.supervised ? '127.0.0.20' : '127.0.0.1',port:proxyPort}));
        const session = newSession();
        const frames = new PacketBuffer();
        let phase = -1, pending = Buffer.alloc(0);
        client.on('data', bytes => {
            pending = Buffer.concat([pending, bytes]);
            while (phase < 2 && pending.length >= (phase === -1 ? 4 : 128)) {
                const length = phase === -1 ? 4 : 128;
                pending = pending.subarray(length);
                phase++;
                if (phase < 2) client.write(loginKeys.client[phase]);
                if (phase === 2) {
                    if (classes.latency) {
                        const data=raw('C_CHAT',1,{channel:1,message:'latency fixture'});
                        session.applyFromClient(data);
                        sentAt=process.hrtime.bigint();
                        client.write(data);
                        continue;
                    }
                    const chat = raw('C_CHAT', 1, {channel:1,message:'fixture input'});
                    const pong = raw('C_PONG', 1, {});
                    const data = Buffer.concat(Array.from({length:count},()=>[chat,pong]).flat());
                    session.applyFromClient(data);
                    client.write(data.subarray(0,1));
                    setTimeout(() => { if (!client.destroyed) client.write(data.subarray(1)); }, 5);
                }
            }
            if (phase === 2 && pending.length) {
                session.applyFromServer(pending);
                frames.write(pending);
                pending = Buffer.alloc(0);
                let packet;
                while ((packet = frames.read()) != null) {
                    clientPackets.push(packet.toString('hex'));
                    if (classes.latency) {
                        latencySamples.push(Number(process.hrtime.bigint()-sentAt)/1000);
                        if (latencySamples.length < 550) {
                            const data=raw('C_CHAT',1,{channel:1,message:'latency fixture'});
                            session.applyFromClient(data);
                            sentAt=process.hrtime.bigint();
                            client.write(data);
                        }
                    }
                }
            }
        });
        const deadline = Date.now() + 4000;
        if (classes.latency) {
            while (latencySamples.length<550 && !errors.length && Date.now()<deadline) await delay(5);
            if (errors.length || latencySamples.length!==550) throw Error('Latency fixture did not complete: '+errors.join('; '));
            const samples=latencySamples.slice(50).sort((a,b)=>a-b);
            return {samples:samples.length,p50_us:samples[249],p95_us:samples[474],p99_us:samples[494]};
        }
        const expectedClientPackets = classes.supervised ? 1 : count+1;
        const expectedServerPackets = classes.supervised ? 2 : count+1;
        while ((clientPackets.length < expectedClientPackets || serverPackets.length < expectedServerPackets) && !errors.length && Date.now() < deadline) await delay(10);
        if (clientPackets.length !== expectedClientPackets || serverPackets.length !== expectedServerPackets) errors.push('Expected fixture packets at each endpoint');
        const expectedChat = raw('C_CHAT',1,{channel:1,message:classes.supervised ? 'fixture input' : 'modified fixture'}).toString('hex');
        if (!serverPackets.includes(expectedChat)) errors.push('Modified chat did not reach server fixture');
        if (!serverPackets.includes(raw('C_PONG',1,{}).toString('hex'))) errors.push('Nested pong did not reach server fixture');
        if (errors.length) throw Error(errors.join('; '));
        if (classes.stress) return {passed:true,input_packets:count*2,server_packets:serverPackets.length,client_packets:clientPackets.length,
            modified_chat_packets:serverPackets.filter(p=>p===expectedChat).length,hook_callbacks:trace.length};
        let closeFlushed = null;
        if (!classes.supervised) {
            connection.dispatch.write(true,'C_PONG',1,{});
            connection.close();
            const deadline=Date.now()+2000;
            while (serverPackets.length<3 && Date.now()<deadline) await delay(10);
            closeFlushed=serverPackets.length===3;
            if (!closeFlushed) throw Error('Closing the connection discarded the final packet');
        }
        if (classes.supervised) await delay(150);
        return {trace,server_packets:serverPackets,client_packets:clientPackets,
            loaded_mods:classes.supervised ? JSON.parse(process.env.TTB_FIXTURE_MOD_NAMES || '[]') : names,
            shared_command_base:classes.supervised ? null : true, hooks_observed:trace.length,close_flushed:closeFlushed};
    } finally {
        if (nativeServer) nativeServer.close();
        if (manager) {
            if (previousCamera) manager.get('camera-control').settings = previousCamera;
            if (connection && connection.dispatch) manager.unloadAllNetwork(connection.dispatch);
            manager.destructor();
        }
        if (connection) connection.close();
        for (const socket of sockets) socket.destroy();
        await Promise.all(servers.map(server => new Promise(resolve => server.close(resolve))));
    }
}

(async () => {
    if (process.env.TTB_FIXTURE_INTERFACE_PORT) {
        const result = await exercise({supervised:true});
        fs.writeFileSync(output,JSON.stringify({mode:'supervised Rust runtime through client-interface server list',passed:true,result},null,2));
        process.exit(0);
        return;
    }
    const legacy = await exercise(original);
    const rust = await exercise(native);
    const transport = await exercise({transport:true});
    const burst = await exercise({transport:true,stress:true});
    const latency=[];
    for (const [round,order] of [
        ['legacy','rust_wire','rust_tcp'],
        ['rust_tcp','legacy','rust_wire'],
        ['rust_wire','rust_tcp','legacy']
    ].entries()) {
        for (const mode of order) {
            const classes=mode==='legacy'?original:mode==='rust_wire'?native:{transport:true};
            latency.push({round:round+1,mode,...await exercise({...classes,latency:true})});
        }
    }
    const packetMatch = JSON.stringify(legacy.server_packets) === JSON.stringify(rust.server_packets) &&
        JSON.stringify(legacy.client_packets) === JSON.stringify(rust.client_packets) &&
        JSON.stringify(legacy.server_packets) === JSON.stringify(transport.server_packets) &&
        JSON.stringify(legacy.client_packets) === JSON.stringify(transport.client_packets);
    const traceMatch = JSON.stringify(legacy.trace) === JSON.stringify(rust.trace) &&
        JSON.stringify(legacy.trace) === JSON.stringify(transport.trace);
    fs.writeFileSync(output,JSON.stringify({mode:'real loopback TCP with original JS mods',legacy,rust,transport,burst,latency,
        packets_identical:packetMatch, callback_order_identical:traceMatch},null,2));
    process.exit(packetMatch && traceMatch ? 0 : 1);
})().catch(error => {
    fs.writeFileSync(output,JSON.stringify({error:error.stack},null,2));
    process.exit(1);
});

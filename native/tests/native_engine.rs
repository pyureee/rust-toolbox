use std::{
    collections::BTreeMap,
    fs,
    io::{Read, Write},
    net::{Shutdown, TcpListener, TcpStream},
    sync::{Arc, Mutex},
    thread,
    time::Duration,
};
use toolbox_core::{
    Dispatch, FieldValue, HookFilter, HookOptions, PaddingTable, ParsedHookOutcome,
    ProtocolCatalog, ProxyConnection, RawHookOutcome, Session,
};
use toolbox_native::transport::{ConnectionHandler, Event, Listener};

fn catalog() -> (tempfile::TempDir, Arc<ProtocolCatalog>) {
    let temp = tempfile::tempdir().unwrap();
    fs::create_dir(temp.path().join("definitions")).unwrap();
    fs::write(
        temp.path().join("data.json"),
        r#"{"maps":{"1":{"S_PING":1,"C_PONG":2,"VALUE":3}}}"#,
    )
    .unwrap();
    for (name, definition) in [("S_PING", ""), ("C_PONG", ""), ("VALUE", "uint32 value")] {
        fs::write(
            temp.path().join(format!("definitions/{name}.1.def")),
            definition,
        )
        .unwrap();
    }
    let catalog = Arc::new(ProtocolCatalog::load(temp.path(), "pc", 100).unwrap());
    (temp, catalog)
}

fn dispatch(catalog: Arc<ProtocolCatalog>) -> Dispatch {
    Dispatch::new(
        catalog,
        Arc::new(PaddingTable::default()),
        1,
        100,
        0,
        "pc",
        false,
    )
}

fn all() -> HookOptions {
    HookOptions {
        filter: HookFilter {
            fake: None,
            ..HookFilter::default()
        },
        ..HookOptions::default()
    }
}

#[test]
fn same_hook_reentry_equal_order_and_self_unload_match_original_dispatch() {
    let (_temp, catalog) = catalog();
    let mut dispatch = dispatch(catalog);
    let trace = Arc::new(Mutex::new(Vec::new()));
    let calls = trace.clone();
    dispatch
        .hook_raw("a", "*", all(), move |dispatch, _, _, _, fake, _| {
            calls
                .lock()
                .unwrap()
                .push(if fake { "a-nested" } else { "a-outer" });
            if !fake {
                dispatch
                    .write_message(false, "S_PING", Some(1), &BTreeMap::new())
                    .unwrap();
            }
            RawHookOutcome::Pass
        })
        .unwrap();
    let calls = trace.clone();
    dispatch
        .hook_event("b", "S_PING", all(), move |_, meta| {
            calls
                .lock()
                .unwrap()
                .push(if meta.fake { "b-nested" } else { "b-outer" });
            None
        })
        .unwrap();
    dispatch.handle(vec![4, 0, 1, 0], true, false).unwrap();
    assert_eq!(
        *trace.lock().unwrap(),
        ["a-outer", "a-nested", "b-nested", "b-outer"]
    );
    trace.lock().unwrap().clear();
    dispatch.reset();
    let calls = trace.clone();
    dispatch
        .hook_event("self", "S_PING", all(), move |dispatch, _| {
            calls.lock().unwrap().push("self");
            dispatch.unhook_module("self");
            dispatch
                .write_message(false, "S_PING", Some(1), &BTreeMap::new())
                .unwrap();
            None
        })
        .unwrap();
    dispatch.handle(vec![4, 0, 1, 0], true, false).unwrap();
    dispatch.handle(vec![4, 0, 1, 0], true, false).unwrap();
    assert_eq!(*trace.lock().unwrap(), ["self"]);
}

#[test]
fn unhook_keeps_the_active_group_snapshot_and_parsed_pass_keeps_original_values() {
    let (_temp, catalog) = catalog();
    let mut dispatch = dispatch(catalog);
    let trace = Arc::new(Mutex::new(Vec::new()));
    let calls = trace.clone();
    dispatch
        .hook_event("a", "S_PING", all(), move |dispatch, _| {
            calls.lock().unwrap().push("a");
            dispatch.unhook_module("b");
            None
        })
        .unwrap();
    let calls = trace.clone();
    dispatch
        .hook_event("b", "S_PING", all(), move |_, _| {
            calls.lock().unwrap().push("b");
            None
        })
        .unwrap();
    dispatch.handle(vec![4, 0, 1, 0], true, false).unwrap();
    dispatch.handle(vec![4, 0, 1, 0], true, false).unwrap();
    assert_eq!(*trace.lock().unwrap(), ["a", "b", "a"]);
    dispatch
        .hook_parsed("mutator", "VALUE", Some(1), all(), |_, event, _, _| {
            event.insert("value".into(), FieldValue::UInt32(99));
            ParsedHookOutcome::Pass
        })
        .unwrap();
    dispatch
        .hook_parsed("observer", "VALUE", Some(1), all(), |_, event, _, _| {
            assert_eq!(event["value"], FieldValue::UInt32(7));
            ParsedHookOutcome::Pass
        })
        .unwrap();
    let input = vec![8, 0, 3, 0, 7, 0, 0, 0];
    assert_eq!(
        dispatch.handle(input.clone(), true, false).unwrap(),
        Some(input)
    );
    assert!(dispatch.hook_errors.is_empty());
}

#[test]
fn the_first_callback_can_swap_hooks_for_the_packet_that_is_coming_in() {
    let (_temp, catalog) = catalog();
    let mut dispatch = dispatch(catalog);
    let trace = Arc::new(Mutex::new(Vec::new()));
    let calls = trace.clone();
    dispatch
        .hook_event("old", "S_PING", all(), move |_, _| {
            calls.lock().unwrap().push("old");
            None
        })
        .unwrap();
    let calls = trace.clone();
    let first: toolbox_core::dispatch::First = Arc::new(move |dispatch, packet| {
        assert_eq!(packet, [4, 0, 1, 0]);
        calls.lock().unwrap().push("first");
        dispatch.unhook_module("old");
        dispatch.unhook_module("new");
        let calls = calls.clone();
        dispatch
            .hook_event("new", "S_PING", all(), move |_, _| {
                calls.lock().unwrap().push("new");
                None
            })
            .unwrap();
    });
    assert!(dispatch.set_first("S_NOTHING", first.clone()).is_err());
    dispatch.set_first("S_PING", first).unwrap();
    // Only a packet from the server itself counts, not one that a mod made or another one.
    dispatch.handle(vec![4, 0, 1, 0], true, true).unwrap();
    dispatch.handle(vec![4, 0, 1, 0], false, false).unwrap();
    dispatch.handle(vec![8, 0, 3, 0, 7, 0, 0, 0], true, false).unwrap();
    assert!(!trace.lock().unwrap().contains(&"first"));
    trace.lock().unwrap().clear();
    let packet = vec![4, 0, 1, 0];
    assert_eq!(dispatch.handle(packet.clone(), true, false).unwrap(), Some(packet));
    assert_eq!(*trace.lock().unwrap(), ["first", "new"]);
    dispatch.clear_first();
    dispatch.handle(vec![4, 0, 1, 0], true, false).unwrap();
    assert_eq!(*trace.lock().unwrap(), ["first", "new", "new"]);
}

#[test]
fn malformed_parsed_hook_does_not_remove_it_or_skip_later_raw_hooks() {
    let (_temp, catalog) = catalog();
    let mut dispatch = dispatch(catalog);
    dispatch
        .hook_parsed("parser", "VALUE", Some(1), all(), |_, _, _, _| {
            ParsedHookOutcome::Pass
        })
        .unwrap();
    let count = Arc::new(Mutex::new(0));
    let calls = count.clone();
    dispatch
        .hook_raw("later", "VALUE", all(), move |_, _, _, _, _, _| {
            *calls.lock().unwrap() += 1;
            RawHookOutcome::Pass
        })
        .unwrap();
    dispatch.handle(vec![4, 0, 3, 0], true, false).unwrap();
    dispatch
        .handle(vec![8, 0, 3, 0, 7, 0, 0, 0], true, false)
        .unwrap();
    assert_eq!(*count.lock().unwrap(), 2);
    assert_eq!(dispatch.hook_errors.len(), 1);
}

#[test]
fn raw_allow_once_and_nested_depth_limit_keep_the_session_usable() {
    let (_temp, catalog) = catalog();
    let mut dispatch = dispatch(catalog);
    dispatch
        .hook_raw("silence", "S_PING", all(), |_, _, _, _, _, _| {
            RawHookOutcome::Silenced
        })
        .unwrap();
    let mut options = all();
    options.filter.silenced = None;
    dispatch
        .hook_raw("allow", "S_PING", options, |_, _, _, _, _, _| {
            RawHookOutcome::Allowed
        })
        .unwrap();
    assert_eq!(
        dispatch.handle(vec![4, 0, 1, 0], true, false).unwrap(),
        Some(vec![4, 0, 1, 0])
    );
    dispatch.reset();
    let calls = Arc::new(Mutex::new(0));
    let observed = calls.clone();
    let mut options = all();
    options.once = true;
    dispatch
        .hook_event("once", "S_PING", options, move |dispatch, _| {
            *observed.lock().unwrap() += 1;
            dispatch
                .write_message(false, "S_PING", Some(1), &BTreeMap::new())
                .unwrap();
            None
        })
        .unwrap();
    dispatch.handle(vec![4, 0, 1, 0], true, false).unwrap();
    assert_eq!(*calls.lock().unwrap(), 1);
    dispatch.reset();
    let count = Arc::new(Mutex::new(0));
    let observed = count.clone();
    dispatch
        .hook_event("recursive", "S_PING", all(), move |dispatch, _| {
            *observed.lock().unwrap() += 1;
            let _ = dispatch.write_message(false, "S_PING", Some(1), &BTreeMap::new());
            None
        })
        .unwrap();
    dispatch.handle(vec![4, 0, 1, 0], true, false).unwrap();
    assert_eq!(*count.lock().unwrap(), 64);
    dispatch.unhook_module("recursive");
    assert_eq!(
        dispatch.handle(vec![4, 0, 1, 0], true, false).unwrap(),
        Some(vec![4, 0, 1, 0])
    );
}

fn endpoint(mut stream: TcpStream, server: bool) -> (TcpStream, Session) {
    stream
        .set_read_timeout(Some(Duration::from_secs(3)))
        .unwrap();
    stream
        .set_write_timeout(Some(Duration::from_secs(3)))
        .unwrap();
    stream.set_nodelay(true).unwrap();
    let mut session = Session::new(1, 100);
    session.client_keys = [[0x11; 128], [0x22; 128]];
    session.server_keys = [[0x33; 128], [0x44; 128]];
    if server {
        stream.write_all(&[1, 0, 0, 0]).unwrap();
    } else {
        let mut marker = [0; 4];
        stream.read_exact(&mut marker).unwrap();
        assert_eq!(marker, [1, 0, 0, 0]);
    }
    for i in 0..2 {
        let mut key = [0; 128];
        if server {
            stream.read_exact(&mut key).unwrap();
            assert_eq!(key, session.client_keys[i]);
            stream.write_all(&session.server_keys[i]).unwrap();
        } else {
            stream.write_all(&session.client_keys[i]).unwrap();
            stream.read_exact(&mut key).unwrap();
            assert_eq!(key, session.server_keys[i]);
        }
    }
    session.init();
    (stream, session)
}

#[test]
fn real_sockets_forward_encrypted_nested_writes_final_response_and_join_on_stop() {
    let (_temp, catalog) = catalog();
    let upstream = TcpListener::bind("127.0.0.1:0").unwrap();
    let target = upstream.local_addr().unwrap();
    let upstream_worker = thread::spawn(move || {
        let (stream, _) = upstream.accept().unwrap();
        let (mut stream, mut crypto) = endpoint(stream, true);
        let mut request = [0; 4];
        stream.read_exact(&mut request).unwrap();
        crypto.apply_from_client(&mut request);
        assert_eq!(request, [4, 0, 2, 0]);
        let mut eof = [0; 1];
        assert_eq!(stream.read(&mut eof).unwrap(), 0);
        let mut final_packet = vec![4, 0, 1, 0];
        crypto.apply_to_client(&mut final_packet);
        stream.write_all(&final_packet).unwrap();
        stream.shutdown(Shutdown::Write).unwrap();
    });
    let trace = Arc::new(Mutex::new(Vec::new()));
    let events = trace.clone();
    let mut listener = Listener::bind(
        "127.0.0.1:0".parse().unwrap(),
        target,
        Arc::new(move |_| {
            let mut connection = ProxyConnection::new(
                catalog.clone(),
                Arc::new(PaddingTable::default()),
                1,
                100,
                0,
                "pc",
                false,
            );
            connection.dispatch.hook_event(
                "nested",
                "S_PING",
                HookOptions::default(),
                |dispatch, _| {
                    dispatch
                        .write_message(false, "S_PING", Some(1), &BTreeMap::new())
                        .unwrap();
                    None
                },
            )?;
            Ok(Box::new(connection))
        }),
        Arc::new(move |event| {
            if !matches!(event, Event::Stage(..)) {
                events.lock().unwrap().push(event);
            }
        }),
    )
    .unwrap();
    let address = listener.address();
    let (mut client, mut crypto) = endpoint(TcpStream::connect(address).unwrap(), false);
    let mut request = vec![4, 0, 2, 0];
    crypto.apply_to_server(&mut request);
    // Fragmented encrypted input exercises framing at the socket boundary.
    client.write_all(&request[..2]).unwrap();
    client.write_all(&request[2..]).unwrap();
    client.shutdown(Shutdown::Write).unwrap();
    let mut packets = Vec::new();
    client.read_to_end(&mut packets).unwrap();
    crypto.apply_from_server(&mut packets);
    assert_eq!(packets, [4, 0, 1, 0, 4, 0, 1, 0]);
    upstream_worker.join().unwrap();
    listener.stop();
    assert_eq!(listener.active_connections(), 0);
    assert_eq!(
        *trace.lock().unwrap(),
        [Event::Open(1), Event::Running(1), Event::Closed(1, None)]
    );
    assert!(TcpStream::connect(address).is_err());
    // Rebind proves the accept thread released the listener before stop returned.
    TcpListener::bind(address).unwrap();
}

#[test]
fn delayed_fragmented_key_exchange_holds_startup_packets_and_mod_timers() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    struct Startup {
        connection: ProxyConnection,
        ticks: Arc<AtomicUsize>,
    }
    impl ConnectionHandler for Startup {
        fn connection(&mut self) -> &mut ProxyConnection {
            &mut self.connection
        }
        fn tick(&mut self) -> anyhow::Result<()> {
            assert_eq!(
                self.connection.state, 2,
                "mod tick ran before encryption initialized"
            );
            if self.ticks.fetch_add(1, Ordering::SeqCst) == 0 {
                self.connection
                    .dispatch
                    .write_raw_packet(true, vec![4, 0, 2, 0])?;
            }
            Ok(())
        }
        fn before_packet(&mut self) -> anyhow::Result<()> {
            assert_eq!(
                self.connection.state, 2,
                "mod mailbox ran on handshake bytes"
            );
            Ok(())
        }
    }
    let (_temp, catalog) = catalog();
    let upstream = TcpListener::bind("127.0.0.1:0").unwrap();
    let (accepted_tx, accepted_rx) = std::sync::mpsc::sync_channel(1);
    let (release_tx, release_rx) = std::sync::mpsc::sync_channel(1);
    let target = upstream.local_addr().unwrap();
    let upstream_worker = thread::spawn(move || {
        let (mut stream, _) = upstream.accept().unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(3)))
            .unwrap();
        accepted_tx.send(()).unwrap();
        release_rx.recv_timeout(Duration::from_secs(3)).unwrap();
        let mut crypto = Session::new(1, 100);
        crypto.client_keys = [[0x11; 128], [0x22; 128]];
        crypto.server_keys = [[0x33; 128], [0x44; 128]];
        for fragment in [&[1u8][..], &[0u8][..], &[0u8, 0][..]] {
            stream.write_all(fragment).unwrap();
        }
        for slot in 0..2 {
            let mut key = [0; 128];
            stream.read_exact(&mut key).unwrap();
            assert_eq!(key, crypto.client_keys[slot]);
            let mut offset = 0;
            for length in [5, 7, 20, 96] {
                stream
                    .write_all(&crypto.server_keys[slot][offset..offset + length])
                    .unwrap();
                offset += length;
            }
        }
        crypto.init();
        let mut timer_packet = [0; 4];
        stream.read_exact(&mut timer_packet).unwrap();
        crypto.apply_from_client(&mut timer_packet);
        assert_eq!(timer_packet, [4, 0, 2, 0]);
        let mut reply = vec![4, 0, 1, 0];
        crypto.apply_to_client(&mut reply);
        stream.write_all(&reply).unwrap();
    });
    let ticks = Arc::new(AtomicUsize::new(0));
    let count = ticks.clone();
    let mut listener = Listener::bind(
        "127.0.0.1:0".parse().unwrap(),
        target,
        Arc::new(move |_| {
            let mut connection = ProxyConnection::new(
                catalog.clone(),
                Arc::new(PaddingTable::default()),
                1,
                100,
                0,
                "pc",
                false,
            );
            connection
                .dispatch
                .write_raw_packet(false, vec![4, 0, 1, 0])?;
            Ok(Box::new(Startup {
                connection,
                ticks: count.clone(),
            }))
        }),
        Arc::new(|_| {}),
    )
    .unwrap();
    let socket = TcpStream::connect(listener.address()).unwrap();
    accepted_rx.recv_timeout(Duration::from_secs(3)).unwrap();
    // Longer than Ping Remover's 500 ms position timer. The server deliberately
    // hasn't sent its marker yet; no module may encrypt or poll during this wait.
    thread::sleep(Duration::from_millis(650));
    assert_eq!(ticks.load(Ordering::SeqCst), 0);
    release_tx.send(()).unwrap();
    let (mut client, mut crypto) = endpoint(socket, false);
    let mut received = [0; 8];
    client.read_exact(&mut received).unwrap();
    crypto.apply_from_server(&mut received);
    assert_eq!(received, [4, 0, 1, 0, 4, 0, 1, 0]);
    assert!(ticks.load(Ordering::SeqCst) > 0);
    upstream_worker.join().unwrap();
    listener.stop();
}

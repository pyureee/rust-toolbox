use serde_json::{json, Value};
use std::{
    io::{BufRead, BufReader, Read, Write},
    net::{TcpListener, TcpStream},
    path::PathBuf,
    sync::{Arc, Mutex},
    thread,
    time::{Duration, Instant},
};
use toolbox_native::translate::{
    backend::{self, NativeFactory, Request},
    detect::{normalize_na, sanitize, Detector},
};
fn source() -> Option<PathBuf> {
    toolbox_native::test_env::reference_path("mods/translate-chat")
}
#[test]
fn language_detection_sanitization_and_all_normalization_entries_match_source() {
    let Some(source) = source() else { return; };
    let Some(reference) =
        toolbox_native::test_env::docs_json("native-translation-text-reference.json")
    else {
        return;
    };
    let detector = Detector::with_locale(&source, reference["locale"].as_str().unwrap()).unwrap();
    for case in reference["cases"].as_array().unwrap() {
        let text = case["text"].as_str().unwrap();
        assert_eq!(sanitize(text), case["sanitized"], "sanitize {text:?}");
        assert_eq!(normalize_na(text), case["normalized"], "normalize {text:?}");
        let actual = detector.detect(text);
        let expected = case["scores"].as_array().unwrap();
        assert_eq!(actual.len(), expected.len(), "language count {text:?}");
        for ((language, score), expected) in actual.into_iter().zip(expected) {
            assert_eq!(json!(language), expected[0], "language {text:?}");
            assert!(
                (score - expected[1].as_f64().unwrap()).abs() < 1e-12,
                "score {text:?}"
            );
        }
    }
    assert_eq!(
        normalize_na(reference["normalization"]["text"].as_str().unwrap()),
        reference["normalization"]["output"]
    );
}
fn read_request(stream: &mut TcpStream) -> (String, Vec<u8>) {
    stream
        .set_read_timeout(Some(Duration::from_secs(2)))
        .unwrap();
    let mut reader = BufReader::new(stream.try_clone().unwrap());
    let mut header = String::new();
    let mut length = 0;
    loop {
        let mut line = String::new();
        reader.read_line(&mut line).unwrap();
        if line == "\r\n" {
            break;
        }
        if let Some(value) = line.to_lowercase().strip_prefix("content-length: ") {
            length = value.trim().parse().unwrap();
        }
        header.push_str(&line);
    }
    let mut body = vec![0; length];
    reader.read_exact(&mut body).unwrap();
    (header, body)
}
#[test]
fn native_http_preserves_the_source_request_and_delivers_a_waking_completion() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let endpoint = format!(
        "http://{}/translate_a/single",
        listener.local_addr().unwrap()
    );
    let server = thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let captured = read_request(&mut stream);
        let body = br#"{"sentences":[{"trans":"Hallo Welt"}]}"#;
        write!(
            stream,
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            body.len()
        )
        .unwrap();
        stream.write_all(body).unwrap();
        captured
    });
    let factory = NativeFactory::loopback(&endpoint).unwrap();
    let (tx, rx) = crossbeam_channel::bounded(4);
    let wake = Arc::new(Mutex::new(Some(Arc::new(move || {
        let _ = tx.try_send(());
    }) as toolbox_native::transport::Wake)));
    let client = factory.create(wake).unwrap();
    let request = Request {
        id: 1,
        text: "snow 雪 & +".into(),
        target: "de".into(),
        source: "auto".into(),
    };
    client.submit(request.clone()).unwrap();
    rx.recv_timeout(Duration::from_secs(3)).unwrap();
    let results = client.take();
    assert_eq!(results.len(), 1);
    assert_eq!(results[0].id, 1);
    assert_eq!(results[0].result, Ok(Some("Hallo Welt".into())));
    client.close();
    assert!(client.submit(request.clone()).is_err());
    let (header, body) = server.join().unwrap();
    assert!(header.starts_with(&format!(
        "POST {} HTTP/1.1",
        backend::url(&endpoint, "de")
            .strip_prefix(&endpoint[..endpoint.find("/translate").unwrap()])
            .unwrap()
    )));
    assert!(header
        .to_lowercase()
        .contains("content-type: application/x-www-form-urlencoded;charset=utf-8"));
    assert!(header.contains(backend::AGENT));
    assert_eq!(
        String::from_utf8(body).unwrap(),
        "sl=auto&tl=de&q=snow+%E9%9B%AA+%26+%2B"
    );
}
#[test]
fn closing_the_http_backend_cancels_an_active_request_and_joins_its_reactor() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let endpoint = format!(
        "http://{}/translate_a/single",
        listener.local_addr().unwrap()
    );
    let (tx, rx) = crossbeam_channel::bounded(1);
    let server = thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        read_request(&mut stream);
        tx.send(()).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(2)))
            .unwrap();
        match stream.read(&mut [0u8; 1]) {
            Ok(0) => true,
            Err(error) => matches!(
                error.kind(),
                std::io::ErrorKind::ConnectionReset
                    | std::io::ErrorKind::ConnectionAborted
                    | std::io::ErrorKind::BrokenPipe
            ),
            _ => false,
        }
    });
    let client = NativeFactory::loopback(&endpoint)
        .unwrap()
        .create(Arc::new(Mutex::new(None)))
        .unwrap();
    client
        .submit(Request {
            id: 1,
            text: "hello".into(),
            target: "de".into(),
            source: "auto".into(),
        })
        .unwrap();
    rx.recv_timeout(Duration::from_secs(3)).unwrap();
    let start = Instant::now();
    client.close();
    assert!(start.elapsed() < Duration::from_secs(1));
    assert!(server.join().unwrap());
    assert!(client.take().is_empty());
}
#[test]
fn settings_upgrade_preserves_unknown_data_and_provider_failures_are_explicit() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("config.json");
    std::fs::write(&path,r#"{"version":1,"root":"keep","data":{"enabled":false,"sourceLang":"ru","targetLang":"de","custom":{"x":1},"sendMode":true,"sendLang":"ja"}}"#).unwrap();
    let settings = toolbox_native::settings::Settings::load(&path, "translate-chat").unwrap();
    assert_eq!(
        settings.data(),
        json!({"enabled":false,"sourceLang":"ru","targetLang":"de","custom":{"x":1},"sendMode":false,"sendLang":"en"})
    );
    settings.save().unwrap();
    let disk: Value = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
    assert_eq!(disk["root"], "keep");
    assert!(backend::parse(b"not json").is_err());
    assert!(backend::parse(br#"{"sentences":[]}"#).is_err());
    assert_eq!(
        backend::parse(br#"{"sentences":[{"trans":null}]}"#).unwrap(),
        Some("null".into())
    );
    assert_eq!(
        backend::parse(br#"{"sentences":[{}]}"#).unwrap(),
        Some("undefined".into())
    );
}

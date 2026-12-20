use crate::catalog::{build_inventory, resolve_load_order};
use crate::codec::{
    build_system_message, compile_def_str, parse_system_message, FieldValue, SkillId, Vec3,
};
use crate::crypto::{PacketBuffer, PaddingTable, Session, TeraCrypto};
use crate::dispatch::{Dispatch, HookFilter, HookOptions, ParsedHookOutcome, RawHookOutcome};
use crate::protocol::{parse_definition_filename, ProtocolCatalog};
use crate::proxy::{GpkManager, NativeClientInterfaceServer, NullTerminatedJsonCodec};
use anyhow::{anyhow, bail, Context, Result};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::fs;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::time::{Duration, Instant};

fn sha256_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    format!("{:x}", hasher.finalize())
}

fn build_fixture_packets(
    catalog: &Arc<ProtocolCatalog>,
    padding_table: &Arc<PaddingTable>,
) -> Result<Vec<(String, u32, bool, BTreeMap<String, FieldValue>, Vec<u8>)>> {
    let mut disp = Dispatch::new(
        Arc::clone(catalog),
        Arc::clone(padding_table),
        376012,
        100,
        2,
        "pc",
        false,
    );
    // Register custom 381290 card opcodes as well so all 3 custom card definitions are exercised
    for (k, v) in catalog.merged_opcode_map("381290") {
        disp.add_opcode(k, v);
    }

    let mut fixtures = Vec::new();

    // 1. C_CHECK_VERSION.1
    {
        let mut m = BTreeMap::new();
        let mut v0 = BTreeMap::new();
        v0.insert("index".to_string(), FieldValue::UInt32(0));
        v0.insert("value".to_string(), FieldValue::UInt32(376012));
        m.insert(
            "version".to_string(),
            FieldValue::Array(vec![FieldValue::Object(v0)]),
        );
        let bytes = disp.write_packet_bytes("C_CHECK_VERSION", Some(1), &m)?;
        fixtures.push(("C_CHECK_VERSION".to_string(), 1, false, m, bytes));
    }

    // 2. C_PLAYER_LOCATION.5
    {
        let mut m = BTreeMap::new();
        m.insert(
            "loc".to_string(),
            FieldValue::Vec3(Vec3::new(1024.5, -2048.25, 512.0)),
        );
        m.insert("w".to_string(), FieldValue::Angle(0.7853982));
        m.insert("lookDirection".to_string(), FieldValue::Angle(0.0));
        m.insert(
            "dest".to_string(),
            FieldValue::Vec3(Vec3::new(1030.0, -2040.0, 512.0)),
        );
        m.insert("type".to_string(), FieldValue::UInt32(7));
        m.insert("jumpDistance".to_string(), FieldValue::UInt16(0));
        m.insert("inShuttle".to_string(), FieldValue::Bool(false));
        m.insert("time".to_string(), FieldValue::UInt32(123456));
        let bytes = disp.write_packet_bytes("C_PLAYER_LOCATION", Some(5), &m)?;
        fixtures.push(("C_PLAYER_LOCATION".to_string(), 5, false, m, bytes));
    }

    // 3. S_PING.1
    {
        let mut m = BTreeMap::new();
        let bytes = disp.write_packet_bytes("S_PING", Some(1), &m)?;
        let parsed = disp.parse_packet("S_PING", Some(1), &bytes)?;
        m = parsed;
        fixtures.push(("S_PING".to_string(), 1, true, m, bytes));
    }

    // 4. C_PONG.1
    {
        let mut m = BTreeMap::new();
        let bytes = disp.write_packet_bytes("C_PONG", Some(1), &m)?;
        let parsed = disp.parse_packet("C_PONG", Some(1), &bytes)?;
        m = parsed;
        fixtures.push(("C_PONG".to_string(), 1, false, m, bytes));
    }

    // 5. C_CHAT.1
    {
        let mut m = BTreeMap::new();
        m.insert("channel".to_string(), FieldValue::UInt32(1));
        m.insert(
            "message".to_string(),
            FieldValue::String("<FONT>Hello Native Rust Toolbox!</FONT>".to_string()),
        );
        let bytes = disp.write_packet_bytes("C_CHAT", Some(1), &m)?;
        fixtures.push(("C_CHAT".to_string(), 1, false, m, bytes));
    }

    // 6. C_CHANGE_EQUIP_PRESET.1 (Executable JS definition)
    {
        let mut m = BTreeMap::new();
        m.insert("gameId".to_string(), FieldValue::UInt64(72057594037927939));
        let mut item1 = BTreeMap::new();
        item1.insert("dbid".to_string(), FieldValue::UInt64(9000112233));
        item1.insert("slot".to_string(), FieldValue::UInt32(1));
        item1.insert("passivitySet".to_string(), FieldValue::UInt32(0));
        let mut item2 = BTreeMap::new();
        item2.insert("dbid".to_string(), FieldValue::UInt64(9000445566));
        item2.insert("slot".to_string(), FieldValue::UInt32(3));
        item2.insert("passivitySet".to_string(), FieldValue::UInt32(1));
        m.insert(
            "items".to_string(),
            FieldValue::Array(vec![FieldValue::Object(item1), FieldValue::Object(item2)]),
        );
        let mut cr1 = BTreeMap::new();
        cr1.insert("slot".to_string(), FieldValue::UInt32(1));
        cr1.insert("id".to_string(), FieldValue::UInt32(89012));
        let mut cr2 = BTreeMap::new();
        cr2.insert("slot".to_string(), FieldValue::UInt32(3));
        cr2.insert("id".to_string(), FieldValue::UInt32(89013));
        m.insert(
            "crystals".to_string(),
            FieldValue::Array(vec![FieldValue::Object(cr1), FieldValue::Object(cr2)]),
        );
        let bytes = disp.write_packet_bytes("C_CHANGE_EQUIP_PRESET", Some(1), &m)?;
        fixtures.push(("C_CHANGE_EQUIP_PRESET".to_string(), 1, false, m, bytes));
    }

    // 7. Custom card definitions: C_CHANGE_CARD_PRESET.1, C_ACTIVATE_CARD_COMBINE_LIST.1, C_DEACTIVATE_CARD_COMBINE_LIST.1
    {
        let mut m = BTreeMap::new();
        m.insert("preset".to_string(), FieldValue::UInt32(2));
        let bytes = disp.write_packet_bytes("C_CHANGE_CARD_PRESET", Some(1), &m)?;
        fixtures.push(("C_CHANGE_CARD_PRESET".to_string(), 1, false, m, bytes));
    }
    {
        let mut m = BTreeMap::new();
        m.insert("id".to_string(), FieldValue::UInt32(101));
        let bytes = disp.write_packet_bytes("C_ACTIVATE_CARD_COMBINE_LIST", Some(1), &m)?;
        fixtures.push((
            "C_ACTIVATE_CARD_COMBINE_LIST".to_string(),
            1,
            false,
            m,
            bytes,
        ));
    }
    {
        let mut m = BTreeMap::new();
        m.insert("id".to_string(), FieldValue::UInt32(101));
        let bytes = disp.write_packet_bytes("C_DEACTIVATE_CARD_COMBINE_LIST", Some(1), &m)?;
        fixtures.push((
            "C_DEACTIVATE_CARD_COMBINE_LIST".to_string(),
            1,
            false,
            m,
            bytes,
        ));
    }

    // 8. S_ACTION_STAGE.9 (skillid, vec3, angle, nested array)
    {
        let mut m = BTreeMap::new();
        m.insert("gameId".to_string(), FieldValue::UInt64(72057594037927939));
        m.insert(
            "loc".to_string(),
            FieldValue::Vec3(Vec3::new(500.0, 600.0, 700.0)),
        );
        m.insert("w".to_string(), FieldValue::Angle(0.5));
        m.insert("templateId".to_string(), FieldValue::UInt32(11001));
        m.insert(
            "skill".to_string(),
            FieldValue::SkillId(SkillId {
                npc: false,
                kind: 1,
                hunting_zone_id: 0,
                id: 110100 & 0xffff,
                has_unk: false,
                reserved: 0,
            }),
        );
        m.insert("stage".to_string(), FieldValue::UInt32(0));
        m.insert("speed".to_string(), FieldValue::Float(1.25));
        m.insert("projectileSpeed".to_string(), FieldValue::Float(1.25));
        m.insert("id".to_string(), FieldValue::UInt32(4444));
        m.insert("effectScale".to_string(), FieldValue::Float(1.0));
        m.insert("moving".to_string(), FieldValue::Bool(false));
        m.insert(
            "dest".to_string(),
            FieldValue::Vec3(Vec3::new(510.0, 610.0, 700.0)),
        );
        m.insert("target".to_string(), FieldValue::UInt64(0));
        let mut anim = BTreeMap::new();
        anim.insert("duration".to_string(), FieldValue::UInt32(450));
        anim.insert("xyRate".to_string(), FieldValue::Float(1.0));
        anim.insert("zRate".to_string(), FieldValue::Float(1.0));
        anim.insert("distance".to_string(), FieldValue::Float(25.0));
        m.insert(
            "animSeq".to_string(),
            FieldValue::Array(vec![FieldValue::Object(anim)]),
        );
        let bytes = disp.write_packet_bytes("S_ACTION_STAGE", Some(9), &m)?;
        let parsed = disp.parse_packet("S_ACTION_STAGE", Some(9), &bytes)?;
        fixtures.push(("S_ACTION_STAGE".to_string(), 9, true, parsed, bytes));
    }

    Ok(fixtures)
}

/// Runs cross-runtime codec & crypto byte-for-byte parity verification between JS (`tera-data-parser` + `tera_network_crypto_99.node`) and Rust (`toolbox_core`).
pub fn run_codec_parity_check(profile_root: &Path) -> Result<Value> {
    let profile_root_buf = crate::profile::normalize_windows_path(profile_root);
    let profile_root = profile_root_buf.as_path();
    let data_dir = profile_root.join("data");
    let catalog = Arc::new(ProtocolCatalog::load(&data_dir, "pc", 100)?);
    let padding_path = profile_root
        .join("node_modules")
        .join("tera-network-proxy")
        .join("lib")
        .join("connection")
        .join("integrity")
        .join("data")
        .join("padding.json");
    let padding_table = Arc::new(PaddingTable::load_from_file(&padding_path)?);

    // 1. Compile all 857 bundled .def, 1 bundled .js, and 3 custom .def files
    let data_json_raw = fs::read_to_string(data_dir.join("data.json"))?;
    let data_json: Value = serde_json::from_str(&data_json_raw)?;
    let protocol_map = data_json["protocol"]
        .as_object()
        .ok_or_else(|| anyhow!("Missing protocol object in data.json"))?;

    let mut bundled_def_compiled = 0usize;
    let mut bundled_js_compiled = 0usize;
    for (filename, content_val) in protocol_map {
        let parsed = parse_definition_filename(filename)
            .ok_or_else(|| anyhow!("Invalid definition filename {}", filename))?;
        if parsed.def_type == "js" {
            bundled_js_compiled += 1;
        } else {
            use base64::Engine as _;
            let b64_str = content_val.as_str().unwrap_or("");
            let decoded = base64::engine::general_purpose::STANDARD.decode(b64_str)?;
            let raw_text = String::from_utf8(decoded)?;
            let _ = compile_def_str(&raw_text, false)?;
            bundled_def_compiled += 1;
        }
    }

    let mut custom_def_compiled = 0usize;
    let custom_dir = data_dir.join("definitions");
    if custom_dir.exists() {
        for entry in fs::read_dir(&custom_dir)? {
            let entry = entry?;
            let fname = entry.file_name().to_string_lossy().to_string();
            if let Some(parsed) = parse_definition_filename(&fname) {
                if parsed.def_type == "def" {
                    let raw_text = fs::read_to_string(entry.path())?;
                    let _ = compile_def_str(&raw_text, false)?;
                    custom_def_compiled += 1;
                }
            }
        }
    }

    // 2. Build fixture packets in Rust and verify JS tera-data-parser produces identical bytes when parsing and re-serializing
    let fixtures = build_fixture_packets(&catalog, &padding_table)?;

    // Also compute Rust TeraCrypto output across 16 buffer sizes (1..1024 bytes)
    let mut key = [0u8; 680];
    for (i, b) in key.iter_mut().enumerate() {
        *b = ((i * 73 + 19) & 0xFF) as u8;
    }
    let mut rust_crypto = TeraCrypto::new(&key)?;
    let chunk_sizes = [
        1usize, 2, 3, 4, 5, 7, 8, 9, 15, 16, 17, 31, 32, 63, 127, 1024,
    ];
    let mut rust_crypto_hex = Vec::new();
    for (idx, &sz) in chunk_sizes.iter().enumerate() {
        let mut buf: Vec<u8> = (0..sz)
            .map(|j| ((j * 37 + idx * 13) & 0xFF) as u8)
            .collect();
        rust_crypto.apply(&mut buf);
        rust_crypto_hex.push(hex_encode(&buf));
    }

    // Write JS verification script to compare against Electron's tera-data-parser & tera_network_crypto_99.node
    let work_dir = profile_root.join(".toolbox-rust-compat");
    fs::create_dir_all(&work_dir)?;
    let input_path = work_dir.join("codec-parity-input.json");
    let output_path = work_dir.join("codec-parity-output.json");
    let script_path = work_dir.join("codec-parity-check.js");

    let fixture_json: Vec<Value> = fixtures
        .iter()
        .map(|(name, ver, incoming, _, bytes)| {
            json!({
                "name": name,
                "version": ver,
                "incoming": incoming,
                "rust_hex": hex_encode(bytes),
            })
        })
        .collect();
    let mut integrity_cases = Vec::new();
    for seed in [None, Some(0), Some(1), Some(0x12345678), Some(u32::MAX)] {
        let mut integrity = crate::crypto::PacketIntegrity::new(seed);
        for (index, opcode) in [10000u16, 10001, 10000, 65535].into_iter().enumerate() {
            let mut packet = vec![0u8; 12 + index * 17];
            for (i, b) in packet.iter_mut().enumerate() {
                *b = (i * 73 + 19) as u8;
            }
            let size = packet.len() as u16;
            packet[..2].copy_from_slice(&size.to_le_bytes());
            packet[2..4].copy_from_slice(&opcode.to_le_bytes());
            integrity.apply(&mut packet, opcode);
            integrity_cases.push(json!({"seed":seed,"opcode":opcode,"packet":hex_encode(&packet)}));
        }
    }

    fs::write(
        &input_path,
        serde_json::to_string_pretty(&json!({
            "fixtures": fixture_json,
            "crypto_key_hex": hex_encode(&key),
            "crypto_chunk_sizes": chunk_sizes,
            "rust_crypto_hex": rust_crypto_hex,
            "integrity_cases": integrity_cases,
        }))?,
    )?;

    let js_code = r#"'use strict';
const fs = require('fs');
const path = require('path');
global.TeraProxy = { DevMode: false, GUIMode: false };
const outFile = path.join(__dirname, 'codec-parity-output.json');
try {
    const profileRoot = path.resolve(__dirname, '..');
    const input = JSON.parse(fs.readFileSync(path.join(__dirname, 'codec-parity-input.json'), 'utf8'));

    // 1. Verify TeraCrypto native add-on byte-for-byte parity
    const TeraCrypto = require(path.join(profileRoot, 'node_modules', 'tera-network-crypto'));
    const keyBuf = Buffer.from(input.crypto_key_hex, 'hex');
    const jsCrypto = new TeraCrypto(keyBuf);
    const cryptoResults = [];
    let cryptoAllMatch = true;
    for (let idx = 0; idx < input.crypto_chunk_sizes.length; idx++) {
        const sz = input.crypto_chunk_sizes[idx];
        const buf = Buffer.alloc(sz);
        for (let j = 0; j < sz; j++) {
            buf[j] = (j * 37 + idx * 13) & 0xff;
        }
        jsCrypto.apply(buf);
        const jsHex = buf.toString('hex');
        const match = jsHex === input.rust_crypto_hex[idx];
        if (!match) cryptoAllMatch = false;
        cryptoResults.push({ size: sz, match });
    }

    // 2. Verify tera-data-parser parse + write byte-for-byte parity on all fixtures
    const { protocol } = require(path.join(profileRoot, 'node_modules', 'tera-data-parser'));
    const dataJson = JSON.parse(fs.readFileSync(path.join(profileRoot, 'data', 'data.json'), 'utf8'));
    const map376012 = Object.assign({}, dataJson.maps['376012']);
    // Merge custom 381290 opcodes
    const customMapLines = fs.readFileSync(path.join(profileRoot, 'data', 'opcodes', 'protocol.381290.map'), 'utf8').split(/\r?\n/);
    for (const line of customMapLines) {
        const parts = line.trim().split(/\s+/);
        if (parts.length === 2) {
            map376012[parts[0]] = Number(parts[1]);
        }
    }

    const protocolMap = {
        name: new Map(),
        code: new Map(),
        padding: (new Array(0x10000)).fill(false)
    };
    for (const [k, v] of Object.entries(map376012)) {
        protocolMap.name.set(k, v);
        protocolMap.code.set(v, k);
    }

    const proto = new protocol(100, 2, protocolMap, 'pc');
    proto.load(path.join(profileRoot, 'data'));

    const packetResults = [];
    let packetsAllMatch = true;
    for (const item of input.fixtures) {
        const rustBuf = Buffer.from(item.rust_hex, 'hex');
        const resolved = proto.resolveIdentifier(item.name, item.version);
        const parsed = proto.parse(resolved, rustBuf);
        const cloned = proto.clone(resolved, parsed);
        let writerError = null;
        if (item.name === 'C_CHANGE_EQUIP_PRESET') {
            try { proto.write(resolved, cloned); } catch (err) { writerError = String(err); }
            // Upstream C_CHANGE_EQUIP_PRESET.1.js writer has 3 upstream bugs:
            // 1-2: lines 76 and 86 reference undeclared `items` and `crystals` instead of `data.items` / `data.crystals`
            // 3: line 101 omits `return buffer_pos;` at the end of writer(buffer, data)
            global.items = cloned.items;
            global.crystals = cloned.crystals;
            const origWriter = resolved.definition.writer;
            resolved.definition.writer = function(buffer, data) {
                origWriter(buffer, data);
                return 20 + 20 * (data.items ? data.items.length : 0) + 12 * (data.crystals ? data.crystals.length : 0);
            };
        }
        const reserialized = proto.write(resolved, cloned);
        const jsHex = reserialized.toString('hex');
        const match = jsHex === item.rust_hex;
        if (!match) packetsAllMatch = false;
        packetResults.push({
            name: item.name,
            version: item.version,
            byte_length: rustBuf.length,
            match,
            reference_writer: item.name === 'C_CHANGE_EQUIP_PRESET' ? 'repaired fixture writer' : 'unmodified',
            original_writer_error: writerError,
            rust_hex: item.rust_hex,
            js_hex: jsHex
        });
    }

    const Integrity = require(path.join(profileRoot, 'node_modules/tera-network-proxy/lib/connection/integrity/packetIntegrity'));
    const integrityInstances = new Map();
    const integrityResults = input.integrity_cases.map(item => {
        if (!integrityInstances.has(item.seed)) integrityInstances.set(item.seed,new Integrity(item.seed));
        const reference = integrityInstances.get(item.seed);
        const packet = Buffer.from(item.packet,'hex');
        reference.apply(packet,item.opcode);
        return {seed:item.seed,opcode:item.opcode,match:packet.toString('hex') === item.packet && reference.validate(packet),
            rust_hex:item.packet,js_hex:packet.toString('hex')};
    });
    const outReport = {
        integrity_all_match: integrityResults.every(r => r.match),
        integrity_results: integrityResults,
        integrity_cases_tested: input.integrity_cases.length,
        crypto_all_match: cryptoAllMatch,
        crypto_buffers_tested: cryptoResults.length,
        packets_all_match: packetsAllMatch,
        packet_results: packetResults
    };
    fs.writeFileSync(outFile, JSON.stringify(outReport, null, 2));
    process.exit(0);
} catch (err) {
    fs.writeFileSync(outFile, JSON.stringify({ error: err.stack || String(err) }, null, 2));
    process.exit(1);
}
"#;
    fs::write(&script_path, js_code)?;

    let electron_exe = profile_root
        .join("node_modules")
        .join("electron")
        .join("dist")
        .join("electron.exe");
    let status = Command::new(&electron_exe)
        .current_dir(profile_root)
        .env("ELECTRON_RUN_AS_NODE", "1")
        .arg(&script_path)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .context("Failed to execute Electron node parity check")?;

    let js_report_raw = fs::read_to_string(&output_path)?;
    let js_report: Value = serde_json::from_str(&js_report_raw)?;
    if let Some(err) = js_report.get("error") {
        bail!("Codec parity script failed: {}", err);
    }
    if !status.success() {
        bail!(
            "Codec parity script exited with non-zero status: {}",
            status
        );
    }

    let sys_code_to_name = BTreeMap::from([(888u16, "SMT_TEST_MSG".to_string())]);
    let sys_name_to_code = BTreeMap::from([("SMT_TEST_MSG".to_string(), 888u16)]);
    let raw_sys = "@888\x0bitem\x0b@item:12345\x0bplayer\x0bAsura";
    let parsed_sys = parse_system_message(raw_sys, &sys_code_to_name)?;
    let rebuilt_sys = build_system_message(&parsed_sys.id, &parsed_sys.tokens, &sys_name_to_code)?;

    Ok(json!({
        "profile": profile_root,
        "bundled_def_compiled": bundled_def_compiled,
        "bundled_js_compiled": bundled_js_compiled,
        "custom_def_compiled": custom_def_compiled,
        "crypto_all_match": js_report["crypto_all_match"],
        "crypto_buffers_tested": js_report["crypto_buffers_tested"],
        "integrity_all_match": js_report["integrity_all_match"],
        "integrity_cases_tested": js_report["integrity_cases_tested"],
        "integrity_results": js_report["integrity_results"],
        "packets_all_match": js_report["packets_all_match"],
        "packet_results": js_report["packet_results"],
        "system_message_roundtrip_match": rebuilt_sys == raw_sys,
    }))
}

fn hex_encode(bytes: &[u8]) -> String {
    let mut s = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        use std::fmt::Write;
        let _ = write!(&mut s, "{:02x}", b);
    }
    s
}

fn run_js_probe(profile: &Path, script: &Path, output: &Path, as_node: bool) -> Result<Value> {
    let user_data = script
        .parent()
        .context("Missing probe directory")?
        .join("user-data");
    let mut command = Command::new(profile.join("node_modules/electron/dist/electron.exe"));
    command
        .current_dir(profile)
        .arg(script)
        .arg(format!("--user-data-dir={}", user_data.display()))
        .env_remove("ELECTRON_RUN_AS_NODE")
        .env("ELECTRON_NO_ATTACH_CONSOLE", "1")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    if as_node {
        command.env("ELECTRON_RUN_AS_NODE", "1");
    }
    let mut child = command
        .spawn()
        .with_context(|| format!("Starting {}", script.display()))?;
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        if let Some(status) = child.try_wait()? {
            let bytes = fs::read(output).with_context(|| {
                format!("{} exited with {status} without a report", script.display())
            })?;
            let report: Value = serde_json::from_slice(&bytes)?;
            if !status.success() && report.get("error").is_none() {
                bail!("{} exited with {status}: {report}", script.display());
            }
            return Ok(report);
        }
        if Instant::now() >= deadline {
            child.kill()?;
            child.wait()?;
            bail!("{} exceeded the 30 second deadline", script.display());
        }
        std::thread::sleep(Duration::from_millis(30));
    }
}

pub fn verify_native_connection(profile: &Path) -> Result<Value> {
    let profile = crate::profile::normalize_windows_path(profile);
    let native = crate::engine::stage_native_connection(&profile)?;
    let work = tempfile::Builder::new()
        .prefix(".toolbox-probe-")
        .tempdir_in(&profile)?;
    let script = work.path().join("verify-native-connection.js");
    let output = work.path().join("native-connection-output.json");
    fs::write(
        work.path().join("native-connection.js"),
        include_bytes!("native_connection.js"),
    )?;
    let source = include_str!("native_connection_check.js").replace(
        "process.env.TTB_NATIVE_CONNECTION",
        &serde_json::to_string(&native)?,
    );
    fs::write(&script, &source)?;
    let mut report = run_js_probe(&profile, &script, &output, true)?;
    let core = profile
        .parent()
        .context("Missing profile parent")?
        .join("test-core");
    if core.is_dir() {
        use crate::engine::{EngineStatus, EngineSupervisor};
        for backend in [
            crate::engine::EngineBackend::Rust,
            crate::engine::EngineBackend::RustTcp,
        ] {
            let supervisor = EngineSupervisor::with_backend(core.clone(), backend);
            supervisor.start_fixture()?;
            let ready = supervisor.wait_for_ready(Duration::from_secs(15))?;
            let EngineStatus::Ready { listen_port, .. } = ready else {
                bail!("Expected a ready runtime")
            };
            let core_inventory = build_inventory(&core)?;
            let names: Vec<_> = core_inventory
                .mods
                .iter()
                .filter(|m| !m.disabled)
                .map(|m| m.name.clone())
                .collect();
            let source = source
                .replace(
                    "process.env.TTB_FIXTURE_INTERFACE_PORT",
                    &listen_port.to_string(),
                )
                .replace(
                    "process.env.TTB_FIXTURE_MOD_NAMES || '[]'",
                    &serde_json::to_string(&serde_json::to_string(&names)?)?,
                );
            fs::write(&script, source)?;
            let worker_profile = profile.clone();
            let worker_script = script.clone();
            let worker_output = output.clone();
            let worker = std::thread::spawn(move || {
                run_js_probe(&worker_profile, &worker_script, &worker_output, true)
            });
            let mut saw_running = false;
            while !worker.is_finished() {
                saw_running |= matches!(supervisor.status(), EngineStatus::Running { .. });
                std::thread::sleep(Duration::from_millis(10));
            }
            let result = worker
                .join()
                .map_err(|_| anyhow!("Runtime verifier thread failed"))??;
            let field = if backend == crate::engine::EngineBackend::RustTcp {
                "supervised_runtime"
            } else {
                "supervised_stream"
            };
            report[field] = result;
            report[field]["observed_running_state"] = json!(saw_running);
            report[field]["ready_mod_count"] = json!(core_inventory.enabled_entries);
            supervisor.stop()?;
        }
    }
    Ok(report)
}

/// Runs difficult dependency probes for the in-scope everyday profile.
pub fn run_dependency_probes(profile_root: &Path) -> Result<Value> {
    let profile_root_buf = crate::profile::normalize_windows_path(profile_root);
    let profile_root = profile_root_buf.as_path();
    let electron_exe = profile_root
        .join("node_modules")
        .join("electron")
        .join("dist")
        .join("electron.exe");
    if !electron_exe.exists() {
        bail!("Electron binary not found at {}", electron_exe.display());
    }

    // 1. Inspect native binaries on disk (sizes + SHA-256)
    let crypto_99_path = profile_root
        .join("node_modules")
        .join("tera-network-crypto")
        .join("bin")
        .join("tera_network_crypto_99.node");
    let crypto_93_path = profile_root
        .join("node_modules")
        .join("tera-network-crypto")
        .join("bin")
        .join("tera_network_crypto_93.node");
    let scanner_99_path = profile_root
        .join("node_modules")
        .join("tera-client-interface")
        .join("scanner")
        .join("scanner_99.node");
    let scanner_93_path = profile_root
        .join("node_modules")
        .join("tera-client-interface")
        .join("scanner")
        .join("scanner_93.node");
    let dll_32_path = profile_root
        .join("node_modules")
        .join("tera-client-interface")
        .join("tera-client-interface-32.dll");
    let dll_64_path = profile_root
        .join("node_modules")
        .join("tera-client-interface")
        .join("tera-client-interface-64.dll");
    let conn_stats_path = profile_root
        .join("mods")
        .join("ping")
        .join("ConnectionStats.exe");
    let shinra_exe_path = profile_root
        .join("mods")
        .join("shinra-meter-asura")
        .join("ShinraMeter.exe");

    let file_probe = |p: &Path| -> Value {
        if let Ok(bytes) = fs::read(p) {
            json!({
                "path": p,
                "exists": true,
                "size_bytes": bytes.len(),
                "sha256": sha256_hex(&bytes),
            })
        } else {
            json!({
                "path": p,
                "exists": false,
            })
        }
    };

    // 2. Exercise Native Rust GpkManager & NativeClientInterfaceServer (port 9251 fallback)
    let data_dir = profile_root.join("data");
    let catalog = Arc::new(ProtocolCatalog::load(&data_dir, "pc", 100)?);
    let ci_server = NativeClientInterfaceServer::bind_and_start(
        "127.0.0.10",
        0,
        "127.0.0.20",
        9260,
        Arc::clone(&catalog),
    )?;
    let bound_port = ci_server.listen_port;
    let fake_client = tempfile::tempdir()?;
    {
        let mut stream = TcpStream::connect(("127.0.0.10", bound_port))?;
        stream.set_read_timeout(Some(Duration::from_secs(2)))?;
        let info_pkt = NullTerminatedJsonCodec::encode(
            "info",
            json!({
                "pid": std::process::id(),
                "arch": "x64",
                "path": fake_client.path().join("Binaries"),
                "just_started": true,
                "language": "usa",
                "major_patch_version": 100,
                "minor_patch_version": 2,
                "protocol_version": 381290
            }),
        );
        stream.write_all(&info_pkt)?;
        let ready_pkt = NullTerminatedJsonCodec::encode("ready", json!({"protocolVersion":381290}));
        stream.write_all(&ready_pkt)?;
        let sls_pkt = NullTerminatedJsonCodec::encode(
            "get_sls",
            json!({
                "servers": [
                    { "id": 2800, "ip": "127.0.0.1", "port": 7801, "name": "Asura" }
                ]
            }),
        );
        stream.write_all(&sls_pkt)?;
        stream.flush()?;

        let mut codec = NullTerminatedJsonCodec::new();
        let mut buf = [0u8; 4096];
        let mut received_cmds = Vec::new();
        let deadline = Instant::now() + Duration::from_millis(800);
        while Instant::now() < deadline && received_cmds.len() < 2 {
            if let Ok(n) = stream.read(&mut buf) {
                if n == 0 {
                    break;
                }
                for msg in codec.feed(&buf[..n]).into_iter().flatten() {
                    received_cmds.push(msg);
                }
            }
        }
        ci_server.stop();
        if !received_cmds.iter().any(|m| m["command"] == "installgpks")
            || !received_cmds.iter().any(|m| m["command"] == "sls")
            || !ci_server
                .clients
                .lock()
                .unwrap()
                .iter()
                .any(|c| c.protocol_version == 381290)
        {
            bail!("Native client-interface fixture did not observe all responses and ready state");
        }
    }

    // Exercise Rust GpkManager install / refcount / conflict / uninstall
    let gpk_tmp = tempfile::tempdir()?;
    let client_dir = gpk_tmp.path().join("TERA");
    let src_dir = gpk_tmp.path().join("mod_src");
    fs::create_dir_all(&client_dir)?;
    fs::create_dir_all(&src_dir)?;
    let gpk_a = src_dir.join("S1UI_TestA.gpk");
    let gpk_b = src_dir.join("S1UI_TestB.gpk");
    let mut gpk_a_bytes = vec![0xC1, 0x83, 0x2A, 0x9E, 0x84, 0x03];
    gpk_a_bytes.extend_from_slice(b"GPK_CONTENT_SAME");
    let mut gpk_b_bytes = vec![0xC1, 0x83, 0x2A, 0x9E, 0x84, 0x03];
    gpk_b_bytes.extend_from_slice(b"GPK_CONTENT_DIFFERENT");
    fs::write(&gpk_a, &gpk_a_bytes)?;
    fs::write(&gpk_b, &gpk_b_bytes)?;
    let mut gpk_mgr = GpkManager::new("_Toolbox");
    gpk_mgr.install(&client_dir, "S1UI_Test.gpk", &gpk_a, "x64")?;
    // Identical hash increments refcount
    gpk_mgr.install(&client_dir, "S1UI_Test.gpk", &gpk_a, "x64")?;
    // Different hash produces conflict error
    let conflict_detected = gpk_mgr
        .install(&client_dir, "S1UI_Test.gpk", &gpk_b, "x64")
        .is_err();
    gpk_mgr.uninstall_all(&client_dir);
    let first_owner_released = gpk_mgr.has_installed(&client_dir)
        && gpk_mgr.full_path(&client_dir, "S1UI_Test.gpk").is_file();
    gpk_mgr.uninstall_all(&client_dir);
    let gpk_clean_after_uninstall = !gpk_mgr.has_installed(&client_dir)
        && !gpk_mgr.full_path(&client_dir, "S1UI_Test.gpk").exists();

    // 3. Run the Electron Step 4 probe script inside `profile_root` (`local/test`)
    let main_work = tempfile::Builder::new()
        .prefix(".toolbox-probe-")
        .tempdir_in(profile_root)?;
    let work_dir = main_work.path();
    let probe_out_path = work_dir.join("step4-main-probe-output.json");
    let probe_script_path = work_dir.join("step4-main-probe.js");

    let main_probe_js = r#"'use strict';
require('module').wrapper[0] += `'use strict';`;
const fs = require('fs');
const path = require('path');
const http = require('http');
const net = require('net');
const EventEmitter = require('events');
const { app } = require('electron');

const profileRoot = path.resolve(__dirname, '..');
process.chdir(profileRoot);
const outPath = path.join(__dirname, 'step4-main-probe-output.json');

app.on('window-all-closed', (e) => e.preventDefault());
app.commandLine.appendSwitch('force_low_power_gpu');

let currentStep = 'init';
const report = {};
function fail(err) {
    fs.writeFileSync(outPath, JSON.stringify({ step: currentStep, error: err.stack || String(err), partial_report: report }, null, 2));
    app.exit(1);
}
require('electron').dialog.showErrorBox = (title, text) => fail(new Error(title + ': ' + text));
process.on('uncaughtException', fail);
process.on('unhandledRejection', fail);
setTimeout(() => {
    fs.writeFileSync(outPath, JSON.stringify({ error: 'Watchdog timeout at step: ' + currentStep, partial_report: report }, null, 2));
    app.exit(1);
}, 10000);

function httpGetJson(url) {
    return new Promise((resolve, reject) => {
        const req = http.get(url, { agent: false, timeout: 2000 }, (res) => {
            let body = '';
            res.on('data', chunk => body += chunk);
            res.on('end', () => {
                try {
                    resolve({ statusCode: res.statusCode, body: JSON.parse(body) });
                } catch (e) {
                    resolve({ statusCode: res.statusCode, rawBody: body });
                }
            });
        });
        req.on('timeout', () => { req.destroy(new Error('HTTP GET timeout: ' + url)); });
        req.on('error', reject);
    });
}

function httpPostJson(url, payload) {
    return new Promise((resolve, reject) => {
        const data = Buffer.from(JSON.stringify(payload), 'utf8');
        const u = new URL(url);
        const req = http.request({
            hostname: u.hostname,
            port: u.port,
            path: u.pathname,
            method: 'POST',
            agent: false,
            timeout: 2000,
            headers: {
                'Content-Type': 'application/json',
                'Content-Length': data.length,
                'Connection': 'close'
            }
        }, (res) => {
            let body = '';
            res.on('data', chunk => body += chunk);
            res.on('end', () => {
                try {
                    resolve({ statusCode: res.statusCode, body: JSON.parse(body) });
                } catch (_) {
                    resolve({ statusCode: res.statusCode, rawBody: body });
                }
            });
        });
        req.on('timeout', () => { req.destroy(new Error('HTTP POST timeout: ' + url)); });
        req.on('error', reject);
        req.write(data);
        req.end();
    });
}

function checkPortFree(host, port) {
    return new Promise((resolve) => {
        const srv = net.createServer()
            .once('error', () => resolve(false))
            .once('listening', () => srv.close(() => resolve(true)))
            .listen({ port, host, exclusive: true });
    });
}

async function runProbes() {
    currentStep = 'native_runtime';

    // A. Native runtime & add-on probes
    const TeraCrypto = require(path.join(profileRoot, 'node_modules', 'tera-network-crypto'));
    const testKey = Buffer.alloc(680, 0x42);
    const cryptoInst = new TeraCrypto(testKey);
    const testBuf = Buffer.from('NativeAddonProbe12345678', 'utf8');
    cryptoInst.apply(testBuf);

    const Scanner = require(path.join(profileRoot, 'node_modules', 'tera-client-interface', 'scanner'));
    const scannerMethods = Object.getOwnPropertyNames(Scanner.prototype).filter(m => m !== 'constructor');

    report.native_runtime = {
        electron_version: process.versions.electron,
        node_version: process.versions.node,
        abi_modules: process.versions.modules,
        arch: process.arch,
        platform: process.platform,
        crypto_99_loaded: true,
        crypto_probe_hex: testBuf.toString('hex'),
        scanner_99_loaded: typeof Scanner === 'function',
        scanner_prototype_methods: scannerMethods
    };

    // B. Initialize ModManager + real Dispatch for Shared JS Objects & Mod-Owned UIs
    const { initGlobalSettings } = require(path.join(profileRoot, 'bin', 'utils'));
    const { loadConfig } = require(path.join(profileRoot, 'bin', 'config'));
    const { InitializeDefaultInstance } = require(path.join(profileRoot, 'node_modules', 'tera-toolbox-mui'));
    await initGlobalSettings(false);
    const proxyConfig = loadConfig(false);
    InitializeDefaultInstance(proxyConfig.uilanguage || 'en');
    global.TeraProxy.GUIMode = true;
    global.TeraProxy.DevMode = false;
    global.TeraProxy.GUITheme = 'dark';

    const ModManager = require(path.join(profileRoot, 'bin', 'mod-manager'));
    const modManager = new ModManager(path.join(profileRoot, 'mods'));
    const {listModuleInfos} = require(path.join(profileRoot, 'node_modules', 'tera-mod-management'));
    const selected = ['command', 'tera-game-state', 'library', 'ping', 'camera-control', 'macro-maker', 'packet-logger'];
    const pingConfig = require(path.join(profileRoot, 'mods', 'ping', 'config.json'));
    pingConfig.usingVPN = true; // Use the mod's built-in fallback for this fixture process only.
    for (const info of listModuleInfos(path.join(profileRoot, 'mods'))) {
        if (selected.includes(info.name) && !info.disabled) modManager.installedMods.set(info.name, info);
    }
    for (const name of selected) if (!modManager.load(name, false)) throw Error('Cannot load fixture dependency ' + name);

    const dataJson = JSON.parse(fs.readFileSync(path.join(profileRoot, 'data', 'data.json'), 'utf8'));
    const protocolMap = Object.assign({}, dataJson.maps['376012']);
    const Dispatch = require(path.join(profileRoot, 'node_modules', 'tera-network-proxy', 'lib', 'connection', 'dispatch'));

    const clientStub = new EventEmitter();
    clientStub.setMaxListeners(0);
    clientStub.info = {
        arch: 'x64',
        publisher: 'eme',
        platform: 'pc',
        environment: 'live',
        language: 'usa',
        majorPatchVersion: 100,
        minorPatchVersion: 2,
        protocolVersion: 376012,
        path: profileRoot
    };
    clientStub.configureCameraShake = () => {};
    clientStub.flashWindow = () => {};
    clientStub.hasFocus = () => Promise.resolve(true);
    clientStub.queryData = async (query) => query === '/UserData/Template/' ? [
        {attributes: {id: 11001, class: 'warrior', race: 'human', gender: 'male'}}
    ] : [];
    clientStub.installGPK = () => {};
    clientStub.injectDLL = () => {};

    modManager.loadAllClient(clientStub);
    clientStub.emit('ready');
    await new Promise(resolve => setImmediate(resolve));

    const sentClientPackets = [];
    const sentServerPackets = [];
    const connectionStub = {
        metadata: {
            publisher: 'eme',
            platform: 'pc',
            environment: 'live',
            language: 'usa',
            majorPatchVersion: 100,
            minorPatchVersion: 2,
            protocolVersion: 376012,
            maps: { protocol: protocolMap, sysmsg: {} },
            dataFolder: path.join(profileRoot, 'data'),
            serverId: 2800,
            serverList: { 2800: { id: 2800, name: 'Asura', ip: '127.0.0.1', port: 7801 } }
        },
        serverConnection: { remoteAddress: '127.0.0.1' },
        clientInterfaceConnection: clientStub,
        sendClient: (buf) => sentClientPackets.push(Buffer.from(buf)),
        sendServer: (buf) => sentServerPackets.push(Buffer.from(buf))
    };

    const dispatch = new Dispatch(connectionStub);

    // Load core shared mods: command, tera-game-state, library, plus consumer mods ping, camera-control, macro-maker-master
    const cmdMod = modManager.get('command');
    const tgsMod = modManager.get('tera-game-state');
    const libMod = modManager.get('library');
    const pingMod = modManager.get('ping');
    const camMod = modManager.get('camera-control');
    const mmMod = modManager.get('macro-maker');

    tgsMod.loadClientInstance(clientStub, false);
    const cmdNetMod = cmdMod.loadNetworkInstance(dispatch, false);
    const tgsNetMod = tgsMod.loadNetworkInstance(dispatch, false);
    const libNetMod = libMod.loadNetworkInstance(dispatch, false);
    const pingNetMod = pingMod.loadNetworkInstance(dispatch, false);
    const camNetMod = camMod.loadNetworkInstance(dispatch, false);

    const cmdInst = cmdNetMod.instance;
    const tgsInst = tgsNetMod.instance;
    const libInst = libNetMod.instance;
    const camInst = camNetMod.instance;

    // Verify shared JS object identity across consuming mods
    const sharedCommandIdentity = pingNetMod.require.command === cmdInst && camNetMod.require.command === cmdInst;
    const commandsScoped = pingNetMod.command !== camNetMod.command && pingNetMod.command.base === cmdInst.base && camNetMod.command.base === cmdInst.base;
    const sharedGameStateIdentity = (pingNetMod.game === tgsInst) && (camNetMod.game === tgsInst) && (pingNetMod.require['tera-game-state'] === tgsInst);
    const sharedLibrarySubmodules = !!(libInst && libInst.library && libInst.entity && libInst.player && libInst.effect);

    // Simulate S_LOGIN packet through dispatch.handle to verify synchronous state transitions in tera-game-state & library
    let enterGameFiredSync = false;
    tgsInst.on('enter_game', () => { enterGameFiredSync = true; });
    const sLoginBuf = dispatch.toRaw('S_LOGIN', 14, {
        templateId: 11001,
        gameId: 72057594037927939n,
        serverId: 2800,
        playerId: 123456,
        appearance: 0x1122334455667788n,
        level: 70,
        name: 'AsuraTester',
        details: Buffer.alloc(0),
        shape: Buffer.alloc(0)
    });
    dispatch.handle(sLoginBuf, true, false);

    // Load macro-maker after S_LOGIN and immediately unload its 1000ms timer so it does not spawn persistent AutoHotkey.exe child processes during headless verification
    const mmNetMod = mmMod ? mmMod.loadNetworkInstance(dispatch, false) : null;
    const mmInst = mmNetMod ? mmNetMod.instance : null;
    if (mmMod && mmNetMod) {
        mmMod.unloadNetworkInstance(dispatch, false);
    }

    // Exercise command execution (`/8 fov 95`) and verify synchronous mutation of camera-control settings
    const originalCamera = {...camMod.settings};
    cmdInst.exec('camera fov 95');
    const fovAfterCommand = camMod.settings.fovValue;
    camMod.settings = originalCamera;

    // Exercise reload() lifecycle with saveState/loadState and destructor() teardown on camera-control
    const hooksBeforeReload = Array.from(dispatch.hooks.values()).reduce((acc, groups) => acc + groups.reduce((s, g) => s + g.hooks.length, 0), 0);
    camMod.reload(false);
    const reloadedCamInst = camMod.getNetworkInstance(dispatch);
    const hooksAfterReload = Array.from(dispatch.hooks.values()).reduce((acc, groups) => acc + groups.reduce((s, g) => s + g.hooks.length, 0), 0);

    report.shared_js_objects = {
        command_identity_shared: sharedCommandIdentity,
        command_wrappers_scoped_to_each_mod: commandsScoped,
        tera_game_state_identity_shared: sharedGameStateIdentity,
        library_submodules_present: sharedLibrarySubmodules,
        s_login_sync_enter_game: enterGameFiredSync,
        tgs_player_name: tgsInst.me.name,
        tgs_player_level: tgsInst.me.level,
        tgs_player_game_id: String(tgsInst.me.gameId),
        command_exec_fov_updated: fovAfterCommand === 95 || Number(fovAfterCommand) === 95,
        reload_preserved_hook_count: hooksBeforeReload === hooksAfterReload,
        hooks_before_reload: hooksBeforeReload,
        hooks_after_reload: hooksAfterReload,
        reloaded_instance_created: !!reloadedCamInst
    };

    // C. Mod-owned UIs:
    currentStep = 'mod_owned_ui_camera_control';
    // 1. camera-control (tera-mod-ui Settings window)
    const Settings = require(path.join(profileRoot, 'node_modules', 'tera-mod-ui', 'settings.js'));
    let camUiOpened = false;
    let camUiClosed = false;
    // Open via command `fov gui` or Settings instance
    const camStructure = require(path.join(camMod.info.path, 'settings_structure.js'));
    const camUi = new Settings(camMod, camStructure, camMod.settings, { title: 'Camera Control Settings' });
    await new Promise((resolve) => {
        camUi.show();
        if (camUi.ui && camUi.ui.window) {
            camUi.ui.window.webContents.once('did-finish-load', () => {
                camUiOpened = true;
                resolve();
            });
            setTimeout(resolve, 1500);
        } else {
            resolve();
        }
    });
    if (camUi.ui && camUi.ui.window) {
        camUi.ui.window.once('closed', () => { camUiClosed = true; });
    }
    camUi.close();
    await new Promise(r => setTimeout(r, 150));

    // 2. packet-logger-master (Express HTTP + WebSocket UI server + port release on destructor())
    currentStep = 'mod_owned_ui_packet_logger';
    // Stub `electron.shell.openExternal` so `/8 logger` captures the ephemeral HTTP UI URL without launching an external OS browser tab!
    const electronMod = require('electron');
    let openedUrls = [];
    const origOpenExternal = electronMod.shell.openExternal;
    electronMod.shell.openExternal = (url) => {
        openedUrls.push(url);
        return Promise.resolve();
    };
    const plMod = modManager.get('packet-logger');
    const plInst = plMod.loadNetworkInstance(dispatch, false);
    await new Promise(r => setTimeout(r, 200));
    cmdInst.exec('logger');
    const plUrl = openedUrls[0] || 'http://127.0.0.1:0/';
    const plPort = Number(new URL(plUrl).port);
    const savedFiltersResp = plPort > 0 ? await httpGetJson(`${plUrl}savedFilters`) : { statusCode: 0, body: null };
    plMod.unloadNetworkInstance(dispatch, false);
    electronMod.shell.openExternal = origOpenExternal;
    await new Promise(r => setTimeout(r, 200));
    const plPortFreeAfterDestructor = plPort > 0 ? await checkPortFree('127.0.0.1', plPort) : false;

    report.mod_owned_ui_main = {
        camera_control: {
            window_opened: camUiOpened,
            window_closed: camUiClosed
        },
        packet_logger_master: {
            ui_url_requested: plUrl,
            bound_port: plPort,
            http_status: savedFiltersResp.statusCode,
            saved_filters_response: savedFiltersResp.body,
            port_released_on_destructor: plPortFreeAfterDestructor
        }
    };

    // D. External programs:
    currentStep = 'external_interface_rpc';
    // 1. external-interface (RpcServer + DataInterface) + shinra-meter-asura
    const { RpcServer } = require(path.join(profileRoot, 'mods', 'external-interface', 'lib', 'rpc-server'));
    const fakeGlobalMod = {
        parent: {
            networkInstances: new Map([[dispatch, { instance: { mod: cmdNetMod } }]])
        }
    };
    const rpcServer = new RpcServer(fakeGlobalMod, '127.0.0.61', 0);
    const listening = require('events').once(rpcServer.server, 'listening');
    rpcServer.start();
    await listening;
    const testRpcPort = rpcServer.server.address().port;

    const rpcPidResp = await httpPostJson(`http://127.0.0.61:${testRpcPort}/`, {
        jsonrpc: '2.0',
        method: 'getToolboxPID',
        params: {},
        id: 1
    });
    const rpcProtoResp = await httpPostJson(`http://127.0.0.61:${testRpcPort}/`, {
        jsonrpc: '2.0',
        method: 'getProtocolVersion',
        params: {},
        id: 2
    });
    const rpcServerIdResp = await httpPostJson(`http://127.0.0.61:${testRpcPort}/`, {
        jsonrpc: '2.0',
        method: 'getServerId',
        params: {},
        id: 3
    });
    rpcServer.stop();

    // 2. ping (ConnectionStats.exe child process lifecycle)
    currentStep = 'ping_connection_stats';
    const { spawn } = require('child_process');
    const connStatsBin = path.join(profileRoot, 'mods', 'ping', 'ConnectionStats.exe');
    let helper;
    try {
        const child = spawn(connStatsBin, [String(process.pid), '1000', '127.0.0.1'], {stdio: 'ignore', windowsHide: true});
        const closed = new Promise(resolve => child.once('close', (code, signal) => resolve({code, signal})));
        await require('events').once(child, 'spawn');
        await new Promise(r => setTimeout(r, 200));
        const running = child.exitCode === null && child.signalCode === null;
        if (running) child.kill();
        helper = {spawned_pid: child.pid, running_while_alive: running, exit: await closed};
    } catch (error) {
        helper = {spawned_pid: null, running_while_alive: false, error: error.code || error.message};
    }

    // Teardown remaining network instances
    if (mmMod) mmMod.unloadNetworkInstance(dispatch, false);
    camMod.unloadNetworkInstance(dispatch, false);
    pingMod.unloadNetworkInstance(dispatch, false);
    libMod.unloadNetworkInstance(dispatch, false);
    tgsMod.unloadNetworkInstance(dispatch, false);
    cmdMod.unloadNetworkInstance(dispatch, false);

    report.external_programs = {
        external_interface_rpc: {
            rpc_port_tested: testRpcPort,
            data_interface_loaded: false,
            get_toolbox_pid_response: rpcPidResp.body,
            get_protocol_version_response: rpcProtoResp.body,
            get_server_id_response: rpcServerIdResp.body
        },
        ping_mod_backend_for_fixture: 'built-in fallback',
        ping_connection_stats: helper,
        macro_maker_master: {
            loaded_cleanly: !!mmInst
        }
    };

    fs.writeFileSync(outPath, JSON.stringify(report, null, 2));
}

app.whenReady().then(async () => {
    try {
        await runProbes();
        app.exit(0);
    } catch (err) {
        fail(err);
    }
});
"#;
    fs::write(&probe_script_path, main_probe_js)?;

    let main_result = run_js_probe(profile_root, &probe_script_path, &probe_out_path, false)
        .unwrap_or_else(|err| json!({"error": format!("{err:#}")}));
    let main_probe_val = main_result.get("partial_report").unwrap_or(&main_result);

    // 5. Inventory + load/unload order check
    let inv = build_inventory(profile_root)?;
    let order = resolve_load_order(&inv.mods);

    let mut report = json!({
        "profile": profile_root,
        "main_probe_error": main_result.get("error"),
        "main_probe_step_at_failure": main_result.get("step"),
        "step4_1_native_runtime_and_client_interface": {
            "runtime_probe": main_probe_val["native_runtime"],
            "binaries": {
                "tera_network_crypto_99_node": file_probe(&crypto_99_path),
                "tera_network_crypto_93_node": file_probe(&crypto_93_path),
                "scanner_99_node": file_probe(&scanner_99_path),
                "scanner_93_node": file_probe(&scanner_93_path),
                "tera_client_interface_32_dll": file_probe(&dll_32_path),
                "tera_client_interface_64_dll": file_probe(&dll_64_path),
                "connection_stats_exe": file_probe(&conn_stats_path),
                "shinra_meter_exe": file_probe(&shinra_exe_path),
            },
            "rust_native_client_interface_server": {
                "bound_host": "127.0.0.10",
                "bound_port": bound_port,
                "commands_verified": ["info", "ready", "get_sls"],
            },
            "rust_gpk_manager": {
                "install_and_refcount_verified": first_owner_released,
                "conflict_detection_verified": conflict_detected,
                "clean_after_uninstall_all": gpk_clean_after_uninstall,
            }
        },
        "step4_2_shared_js_objects": main_probe_val["shared_js_objects"],
        "step4_3_mod_owned_ui": {
            "camera_control": main_probe_val["mod_owned_ui_main"]["camera_control"],
            "packet_logger_master": main_probe_val["mod_owned_ui_main"]["packet_logger_master"],
        },
        "step4_4_external_programs": main_probe_val["external_programs"],
        "step5_mod_management": {
            "discovered_entries": inv.total_entries,
            "enabled_entries": inv.enabled_entries,
            "load_order_count": order.load_order.len(),
            "unload_order_count": order.unload_order.len(),
            "core_loaded_first": order.load_order.iter().take(2).cloned().collect::<Vec<_>>(),
            "core_unloaded_last": order.unload_order.iter().rev().take(2).cloned().collect::<Vec<_>>(),
        }
    });
    let mut failed = Vec::new();
    for check in [
        "/step4_1_native_runtime_and_client_interface/runtime_probe/crypto_99_loaded",
        "/step4_1_native_runtime_and_client_interface/runtime_probe/scanner_99_loaded",
        "/step4_1_native_runtime_and_client_interface/rust_gpk_manager/install_and_refcount_verified",
        "/step4_1_native_runtime_and_client_interface/rust_gpk_manager/conflict_detection_verified",
        "/step4_1_native_runtime_and_client_interface/rust_gpk_manager/clean_after_uninstall_all",
        "/step4_2_shared_js_objects/command_identity_shared",
        "/step4_2_shared_js_objects/command_wrappers_scoped_to_each_mod",
        "/step4_2_shared_js_objects/tera_game_state_identity_shared",
        "/step4_2_shared_js_objects/library_submodules_present",
        "/step4_2_shared_js_objects/s_login_sync_enter_game",
        "/step4_2_shared_js_objects/command_exec_fov_updated",
        "/step4_2_shared_js_objects/reload_preserved_hook_count",
        "/step4_3_mod_owned_ui/camera_control/window_opened",
        "/step4_3_mod_owned_ui/camera_control/window_closed",
        "/step4_3_mod_owned_ui/packet_logger_master/port_released_on_destructor",
        "/step4_4_external_programs/ping_connection_stats/running_while_alive",
    ] {
        if report.pointer(check).and_then(Value::as_bool) != Some(true) { failed.push(check); }
    }
    if !report["main_probe_error"].is_null() {
        failed.push("/main_probe_error");
    }
    report["failed_checks"] = json!(failed);
    Ok(report)
}

fn percentile_us(sorted_ns: &[u64], pct: f64) -> f64 {
    if sorted_ns.is_empty() {
        return 0.0;
    }
    let idx = ((sorted_ns.len() as f64 - 1.0) * pct).round() as usize;
    sorted_ns[idx.min(sorted_ns.len() - 1)] as f64 / 1000.0
}

fn process_rss_mib() -> Option<f64> {
    #[cfg(windows)]
    {
        use windows_sys::Win32::System::{
            ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS},
            Threading::GetCurrentProcess,
        };
        let mut counters: PROCESS_MEMORY_COUNTERS = unsafe { std::mem::zeroed() };
        let size = std::mem::size_of_val(&counters) as u32;
        counters.cb = size;
        // Windows writes at most size bytes into this live structure.
        let ok = unsafe { GetProcessMemoryInfo(GetCurrentProcess(), &mut counters, size) };
        return (ok != 0).then(|| counters.WorkingSetSize as f64 / (1024.0 * 1024.0));
    }
    #[cfg(not(windows))]
    None
}

/// Runs the Step 6 busy packet fixture benchmark (50,000 packets across 10 realistic packet types)
/// comparing the original JS engine (`tera-data-parser` + `tera-network-proxy` `Dispatch` + `tera_network_crypto_99.node`)
/// against the native Rust engine (`toolbox_core::codec` + `toolbox_core::dispatch::Dispatch` + `toolbox_core::crypto`).
pub fn run_engine_benchmark(profile_root: &Path, iterations: usize) -> Result<Value> {
    let profile_root_buf = crate::profile::normalize_windows_path(profile_root);
    let profile_root = profile_root_buf.as_path();
    let data_dir = profile_root.join("data");
    let catalog = Arc::new(ProtocolCatalog::load(&data_dir, "pc", 100)?);
    let padding_path = profile_root
        .join("node_modules")
        .join("tera-network-proxy")
        .join("lib")
        .join("connection")
        .join("integrity")
        .join("data")
        .join("padding.json");
    let padding_table = Arc::new(PaddingTable::load_from_file(&padding_path)?);
    let fixtures = build_fixture_packets(&catalog, &padding_table)?;

    // Build a 10-packet cycle (`fixtures` has 10 packets); `iterations` cycles = `10 * iterations` total packets.
    let cycles = (iterations / fixtures.len()).max(1);
    let total_packets = cycles * fixtures.len();
    let bytes_per_cycle: usize = fixtures.iter().map(|(_, _, _, _, b)| b.len()).sum();
    let total_bytes = bytes_per_cycle * cycles;

    // 1. Benchmark Native Rust Engine (`Session` decrypt + `PacketBuffer` + `Dispatch::handle` with active hooks + `Session` encrypt)
    let mut rust_disp = Dispatch::new(
        Arc::clone(&catalog),
        Arc::clone(&padding_table),
        376012,
        100,
        2,
        "pc",
        false,
    );
    for (k, v) in catalog.merged_opcode_map("381290") {
        rust_disp.add_opcode(k, v);
    }

    // Register 4 representative hooks matching a busy profile:
    // (a) Global raw hook (like packet-logger / shinra-meter)
    rust_disp.hook_raw(
        "bench-raw",
        "*",
        HookOptions {
            order: -100.0,
            filter: HookFilter::default(),
            once: false,
        },
        |_disp, _code, _data, _inc, _fake, _meta| RawHookOutcome::Pass,
    )?;

    // (b) C_PLAYER_LOCATION parsed hook that modifies `jumpDistance`
    rust_disp.hook_parsed(
        "bench-loc",
        "C_PLAYER_LOCATION",
        Some(5),
        HookOptions::default(),
        |_disp, ev, _fake, _meta| {
            ev.insert("jumpDistance".to_string(), FieldValue::UInt16(1));
            ParsedHookOutcome::Modified
        },
    )?;

    // (c) S_ACTION_STAGE parsed observer hook (like tera-game-state)
    rust_disp.hook_parsed(
        "bench-action",
        "S_ACTION_STAGE",
        Some(9),
        HookOptions::default(),
        |_disp, _ev, _fake, _meta| ParsedHookOutcome::Pass,
    )?;

    // (d) S_PING parsed hook that writes C_PONG synchronously (like ping-remover)
    rust_disp.hook_parsed(
        "bench-ping",
        "S_PING",
        Some(1),
        HookOptions::default(),
        |disp, _ev, _fake, _meta| {
            let pong = BTreeMap::new();
            let _ = disp.write_message(true, "C_PONG", Some(1), &pong);
            ParsedHookOutcome::Pass
        },
    )?;

    let mut sess_in = Session::new(376012, 100);
    sess_in.client_keys = [[0x11; 128], [0x22; 128]];
    sess_in.server_keys = [[0x33; 128], [0x44; 128]];
    sess_in.init();
    let mut sess_out = sess_in.clone_keys();
    let mut fixture_encoder = sess_in.clone_keys();
    let mut pbuf = PacketBuffer::new();

    // Pre-encrypt one cycle wire stream with `sess_in.clone_keys()`
    let mut cycle_plain = Vec::with_capacity(bytes_per_cycle);
    for (_, _, _, _, pkt_bytes) in &fixtures {
        cycle_plain.extend_from_slice(pkt_bytes);
    }
    let mut encrypted_input = cycle_plain.repeat(cycles);
    fixture_encoder.apply_from_server(&mut encrypted_input);

    // Warmup
    for _ in 0..50 {
        for (_, _, incoming, _, pkt_bytes) in &fixtures {
            let _ = rust_disp.handle(pkt_bytes.clone(), *incoming, false)?;
            rust_disp.emitted_packets.clear();
        }
    }

    let mut rust_cycle_latencies_ns = Vec::with_capacity(cycles);
    let t_rust_start = Instant::now();
    let mut nested_writes = 0;
    for input in encrypted_input.chunks_exact(bytes_per_cycle) {
        let c0 = Instant::now();
        let mut wire = input.to_vec();
        sess_in.apply_from_server(&mut wire);
        pbuf.write(&wire)?;
        let mut idx = 0usize;
        while let Some(pkt) = pbuf.read() {
            let fixture = fixtures
                .get(idx)
                .context("Unexpected extra benchmark packet")?;
            if pkt != fixture.4 {
                bail!("Decoded benchmark input differs at {}", fixture.0);
            }
            let incoming = fixture.2;
            if let Some(mut out_pkt) = rust_disp.handle(pkt, incoming, false)? {
                sess_out.apply_to_client(&mut out_pkt);
            }
            nested_writes += rust_disp.emitted_packets.len();
            rust_disp.emitted_packets.clear();
            idx += 1;
        }
        if idx != fixtures.len() {
            bail!(
                "Expected {} packets in each batch, decoded {idx}",
                fixtures.len()
            );
        }
        rust_cycle_latencies_ns.push(c0.elapsed().as_nanos() as u64 / fixtures.len() as u64);
    }
    let rust_total_ms = t_rust_start.elapsed().as_secs_f64() * 1000.0;
    rust_cycle_latencies_ns.sort_unstable();
    if nested_writes != cycles {
        bail!("Expected {cycles} nested writes, got {nested_writes}");
    }
    let rust_rss = process_rss_mib();

    // 2. Benchmark Original JS Engine on the exact same 10-packet cycle and 4 hooks inside Electron node
    let work_dir = profile_root.join(".toolbox-rust-compat");
    fs::create_dir_all(&work_dir)?;
    let bench_in_path = work_dir.join("bench-input.json");
    let bench_out_path = work_dir.join("bench-output.json");
    let bench_script_path = work_dir.join("bench-js-engine.js");

    let fixture_meta: Vec<Value> = fixtures
        .iter()
        .map(|(name, ver, incoming, _, bytes)| {
            json!({
                "name": name,
                "version": ver,
                "incoming": incoming,
                "hex": hex_encode(bytes),
            })
        })
        .collect();
    fs::write(
        &bench_in_path,
        serde_json::to_string(&json!({
            "cycles": cycles,
            "fixtures": fixture_meta,
        }))?,
    )?;

    let js_bench_code = r#"'use strict';
const fs = require('fs');
const path = require('path');
global.TeraProxy = { DevMode: false, GUIMode: false };
const outFile = path.join(__dirname, 'bench-output.json');
try {
    const profileRoot = path.resolve(__dirname, '..');
    const input = JSON.parse(fs.readFileSync(path.join(__dirname, 'bench-input.json'), 'utf8'));

    const Session = require(path.join(profileRoot, 'node_modules', 'tera-network-proxy', 'lib', 'connection', 'encryption'));
    const PacketBuffer = require(path.join(profileRoot, 'node_modules', 'tera-network-proxy', 'lib', 'packetBuffer'));
    const Dispatch = require(path.join(profileRoot, 'node_modules', 'tera-network-proxy', 'lib', 'connection', 'dispatch'));
    const dataJson = JSON.parse(fs.readFileSync(path.join(profileRoot, 'data', 'data.json'), 'utf8'));
    const map376012 = Object.assign({}, dataJson.maps['376012']);
    const customMapLines = fs.readFileSync(path.join(profileRoot, 'data', 'opcodes', 'protocol.381290.map'), 'utf8').split(/\r?\n/);
    for (const line of customMapLines) {
        const parts = line.trim().split(/\s+/);
        if (parts.length === 2) {
            map376012[parts[0]] = Number(parts[1]);
        }
    }

    let nestedWrites = 0;
    const connectionStub = {
        metadata: {
            publisher: 'eme',
            platform: 'pc',
            environment: 'live',
            language: 'usa',
            majorPatchVersion: 100,
            minorPatchVersion: 2,
            protocolVersion: 376012,
            maps: { protocol: map376012, sysmsg: {} },
            dataFolder: path.join(profileRoot, 'data')
        },
        sendClient: () => {},
        sendServer: () => { nestedWrites++; }
    };

    const dispatch = new Dispatch(connectionStub);
    dispatch.hook('bench-raw', '*', 'raw', { order: -100 }, () => {});
    dispatch.hook('bench-loc', 'C_PLAYER_LOCATION', 5, {}, (event) => {
        event.jumpDistance = 1;
        return true;
    });
    dispatch.hook('bench-action', 'S_ACTION_STAGE', 9, {}, () => {});
    dispatch.hook('bench-ping', 'S_PING', 1, {}, () => {
        dispatch.write(true, 'C_PONG', 1, {});
    });

    const sessIn = new Session(376012, 100);
    sessIn.clientKeys = [Buffer.alloc(128, 0x11), Buffer.alloc(128, 0x22)];
    sessIn.serverKeys = [Buffer.alloc(128, 0x33), Buffer.alloc(128, 0x44)];
    sessIn.init();
    const sessOut = sessIn.cloneKeys();
    const pbuf = new PacketBuffer();

    const fixtures = input.fixtures.map(f => ({
        incoming: f.incoming,
        buf: Buffer.from(f.hex, 'hex')
    }));
    const cyclePlain = Buffer.concat(fixtures.map(f => f.buf));
    const encryptedInput = Buffer.alloc(input.cycles * cyclePlain.length, cyclePlain);
    sessIn.cloneKeys().applyFromServer(encryptedInput);

    // Warmup
    for (let w = 0; w < 50; w++) {
        for (const f of fixtures) {
            dispatch.handle(Buffer.from(f.buf), f.incoming, false);
        }
    }

    nestedWrites = 0;
    const perPacketNs = [];
    const t0 = process.hrtime.bigint();
    for (let c = 0; c < input.cycles; c++) {
        const cStart = process.hrtime.bigint();
        const wire = Buffer.from(encryptedInput.subarray(c * cyclePlain.length, (c + 1) * cyclePlain.length));
        sessIn.applyFromServer(wire);
        pbuf.write(wire);
        let idx = 0;
        let pkt;
        while ((pkt = pbuf.read()) != null) {
            if (!fixtures[idx] || !pkt.equals(fixtures[idx].buf)) throw Error('Decoded benchmark input differs');
            const incoming = fixtures[idx].incoming;
            const outPkt = dispatch.handle(pkt, incoming, false);
            if (outPkt) {
                sessOut.applyToClient(outPkt);
            }
            idx++;
        }
        if (idx !== fixtures.length) throw Error('Incomplete benchmark batch');
        const cElapsed = Number(process.hrtime.bigint() - cStart);
        perPacketNs.push(Math.round(cElapsed / fixtures.length));
    }
    const totalMs = Number(process.hrtime.bigint() - t0) / 1e6;
    perPacketNs.sort((a, b) => a - b);
    const rssBytes = process.memoryUsage().rss;
    if (nestedWrites !== input.cycles) throw Error('Nested write count differs: ' + nestedWrites);

    fs.writeFileSync(outFile, JSON.stringify({
        total_ms: totalMs,
        rss_mib: rssBytes / (1024 * 1024),
        p50_us: perPacketNs[Math.floor((perPacketNs.length - 1) * 0.50)] / 1000,
        p95_us: perPacketNs[Math.floor((perPacketNs.length - 1) * 0.95)] / 1000,
        p99_us: perPacketNs[Math.floor((perPacketNs.length - 1) * 0.99)] / 1000
    }, null, 2));
    process.exit(0);
} catch (err) {
    fs.writeFileSync(outFile, JSON.stringify({ error: err.stack || String(err) }, null, 2));
    process.exit(1);
}
"#;
    fs::write(&bench_script_path, js_bench_code)?;

    let electron_exe = profile_root
        .join("node_modules")
        .join("electron")
        .join("dist")
        .join("electron.exe");
    let status = Command::new(&electron_exe)
        .current_dir(profile_root)
        .env("ELECTRON_RUN_AS_NODE", "1")
        .arg(&bench_script_path)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()?;

    let js_bench: Value = serde_json::from_str(&fs::read_to_string(&bench_out_path)?)?;
    if let Some(err) = js_bench.get("error") {
        bail!("JS engine benchmark script failed: {}", err);
    }
    if !status.success() {
        bail!("JS engine benchmark script failed with status: {}", status);
    }
    let js_total_ms = js_bench["total_ms"].as_f64().unwrap_or(1.0);
    let rust_p50_us = percentile_us(&rust_cycle_latencies_ns, 0.50);
    let rust_p95_us = percentile_us(&rust_cycle_latencies_ns, 0.95);
    let rust_p99_us = percentile_us(&rust_cycle_latencies_ns, 0.99);

    Ok(json!({
        "profile": profile_root,
        "total_packets": total_packets,
        "total_bytes": total_bytes,
        "latency_sample": "batch duration divided by packets in that batch",
        "nested_writes_verified_per_engine": nested_writes,
        "fixture_packet_types": fixtures.iter().map(|(n, v, _, _, b)| json!({"name": n, "version": v, "bytes": b.len()})).collect::<Vec<_>>(),
        "rust_native_engine": {
            "total_ms": rust_total_ms,
            "process_rss_mib": rust_rss,
            "throughput_packets_per_sec": (total_packets as f64) / (rust_total_ms / 1000.0),
            "throughput_mib_per_sec": (total_bytes as f64 / (1024.0 * 1024.0)) / (rust_total_ms / 1000.0),
            "per_packet_p50_us": rust_p50_us,
            "per_packet_p95_us": rust_p95_us,
            "per_packet_p99_us": rust_p99_us,
        },
        "original_js_engine": {
            "total_ms": js_total_ms,
            "throughput_packets_per_sec": (total_packets as f64) / (js_total_ms / 1000.0),
            "throughput_mib_per_sec": (total_bytes as f64 / (1024.0 * 1024.0)) / (js_total_ms / 1000.0),
            "per_packet_p50_us": js_bench["p50_us"],
            "per_packet_p95_us": js_bench["p95_us"],
            "per_packet_p99_us": js_bench["p99_us"],
            "process_rss_mib": js_bench["rss_mib"],
        },
        "speedup_ratio": js_total_ms / rust_total_ms,
    }))
}

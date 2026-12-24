//! The app's side: lets a mod use a connection of the app.
use crate::api::{self, Hook, Packet};
use anyhow::{anyhow, Result};
use serde_json::Value;
use std::{cell::{Cell, RefCell}, collections::BTreeMap, panic::{catch_unwind, AssertUnwindSafe}, sync::Arc};
use toolbox_core::{compile_def_str, CompiledDefinition, Dispatch, FlatLayout, FlatReader, HookOptions, PacketView, ParsedSystemMessage};

pub mod packet;

/// A panic of the app must not get into a DLL either.
pub fn guarded<T>(work: impl FnOnce() -> Result<T>) -> Result<T> {
    catch_unwind(AssertUnwindSafe(work)).unwrap_or_else(|_| Err(anyhow!("Toolbox had a problem with this")))
}
/// The app's own connection behind the one a mod has.
pub fn connection(dispatch: &mut api::Dispatch) -> &mut Dispatch {
    // `Dispatch` is the only thing that is a `Connection`.
    unsafe { &mut *dispatch.as_app().cast::<Dispatch>() }
}
/// A panic in a mod goes on here, so that it is handled like one in the app.
fn result<T>(outcome: api::Caught<T>) -> T {
    outcome.unwrap_or_else(|panic| panic!("{panic}"))
}

impl api::Connection for Dispatch {
    fn protocol_version(&self) -> u32 {
        self.protocol_version
    }
    fn major_patch_version(&self) -> u32 {
        self.major_patch_version
    }
    fn minor_patch_version(&self) -> u32 {
        self.minor_patch_version
    }
    fn platform(&self) -> &str {
        &self.platform
    }
    fn opcode_for_name(&self, name: &str) -> Option<u16> {
        Dispatch::opcode_for_name(self, name)
    }
    fn name_for_opcode(&self, code: u16) -> Option<&str> {
        Dispatch::name_for_opcode(self, code)
    }
    fn has_packet_padding(&self, name: &str) -> bool {
        Dispatch::has_packet_padding(self, name)
    }
    fn add_opcode(&mut self, name: &str, code: u16) {
        Dispatch::add_opcode(self, name, code);
    }
    fn latest_version(&mut self, name: &str) -> Result<u32> {
        guarded(|| Ok(Dispatch::get_compiled_definition(self, name, None)?.0))
    }
    fn definition_source(&self, name: &str, version: u32) -> Result<String> {
        Dispatch::definition_source(self, name, version)
    }
    fn definition_readable(&self, name: &str, version: u32) -> Result<bool> {
        Dispatch::definition_readable(self, name, version)
    }
    fn definition_writeable(&self, name: &str, version: u32) -> Result<bool> {
        Dispatch::definition_writeable(self, name, version)
    }
    fn defined_as(&mut self, name: &str, version: u32, source: &str) -> Result<bool> {
        guarded(|| {
            let expected = compile_def_str(source, false)?;
            let (_, current) = Dispatch::get_compiled_definition(self, name, Some(version))?;
            Ok(matches!((&expected, current.as_ref()),
                (CompiledDefinition::Standard { fields: a, .. }, CompiledDefinition::Standard { fields: b, .. }) if a == b))
        })
    }
    fn add_definition(&mut self, name: &str, version: u32, source: &str, overwrite: bool) -> Result<bool> {
        guarded(|| Dispatch::add_definition(self, name, version, source, overwrite))
    }
    fn flat_layout(&mut self, name: &str, version: Option<u32>) -> Result<Option<Arc<FlatLayout>>> {
        guarded(|| Dispatch::flat_layout(self, name, version))
    }
    fn parse_packet(&mut self, name: &str, version: Option<u32>, bytes: &[u8]) -> Result<Packet> {
        guarded(|| Dispatch::parse_packet(self, name, version, bytes))
    }
    fn write_packet_bytes(&mut self, name: &str, version: Option<u32>, packet: &Packet) -> Result<Vec<u8>> {
        guarded(|| Dispatch::write_packet_bytes(self, name, version, packet))
    }
    fn write_message(&mut self, outgoing: bool, name: &str, version: Option<u32>, packet: &Packet) -> Result<bool> {
        guarded(|| Dispatch::write_message(self, outgoing, name, version, packet))
    }
    fn write_raw_packet(&mut self, outgoing: bool, bytes: Vec<u8>) -> Result<bool> {
        guarded(|| Dispatch::write_raw_packet(self, outgoing, bytes))
    }
    fn event(&mut self, name: &str, version: u32, values: &Value) -> Result<Packet> {
        guarded(|| packet::event(self, name, version, values))
    }
    fn send(&mut self, name: &str, version: u32, values: &Value) -> Result<bool> {
        guarded(|| packet::send_ref(self, name, version, values))
    }
    fn shared_packet(&self, version: u32, packet: &Packet) -> Arc<Value> {
        shared_packet(self, version, packet)
    }
    fn parse_system_message(&self, message: &str) -> Result<ParsedSystemMessage> {
        guarded(|| Dispatch::parse_system_message(self, message))
    }
    fn build_system_message(&self, id: &str, tokens: &BTreeMap<String, String>) -> Result<String> {
        Dispatch::build_system_message(self, id, tokens)
    }
    fn hook(&mut self, tag: &str, name: &str, version: Option<u32>, options: HookOptions, hook: Hook) -> Result<u64> {
        guarded(|| match hook {
            Hook::Event(run) => Dispatch::hook_event(self, tag, name, options, move |d, meta| result(run(d, meta))),
            Hook::Raw(run) => Dispatch::hook_raw(self, tag, name, options, move |d, code, bytes, incoming, fake, meta| {
                result(run(d, code, bytes, incoming, fake, meta))
            }),
            Hook::Parsed(run) => Dispatch::hook_parsed(self, tag, name, version, options, move |d, packet, fake, meta| result(run(d, packet, fake, meta))),
            Hook::ReadOnly(run) => {
                Dispatch::hook_parsed_readonly(self, tag, name, version, options, move |d, packet, fake, meta| result(run(d, packet, fake, meta)))
            }
            Hook::Cow(run) => Dispatch::hook_parsed_cow(self, tag, name, version, options, move |d, packet, fake, meta| result(run(d, packet, fake, meta))),
            Hook::Lazy(run) => Dispatch::hook_lazy_readonly(self, tag, name, version, options, move |d, view, fake, meta| result(run(d, view, fake, meta))),
            Hook::LazyCow(run) => Dispatch::hook_lazy_cow(self, tag, name, version, options, move |d, view, fake, meta| result(run(d, view, fake, meta))),
        })
    }
    fn unhook(&mut self, id: u64) -> bool {
        Dispatch::unhook(self, id)
    }
    fn as_app(&mut self) -> *mut () {
        (self as *mut Self).cast()
    }
}
impl api::PacketView for PacketView<'_> {
    fn bytes(&self) -> &[u8] {
        PacketView::bytes(self)
    }
    fn shared_bytes(&mut self) -> Arc<[u8]> {
        PacketView::shared_bytes(self)
    }
    fn version(&self) -> u32 {
        PacketView::version(self)
    }
    fn flat(&self) -> Option<FlatReader<'_>> {
        PacketView::flat(self)
    }
    fn parsed(&mut self, dispatch: &mut api::Dispatch) -> Result<&Packet> {
        PacketView::parsed(self, connection(dispatch))
    }
}

/// Converts a parsed packet to JSON at most once per `(Dispatch::current_packet_epoch, version)`
/// on the current session thread so multiple hooks observing the same packet share one `Arc<Value>`.
pub fn shared_packet(dispatch: &Dispatch, version: u32, fields: &Packet) -> Arc<Value> {
    use crate::game_model::packet;
    let epoch = dispatch.current_packet_epoch();
    if epoch == 0 {
        return Arc::new(Value::Object(packet(fields)));
    }
    thread_local! {
        static CACHE: RefCell<[(u64, u32, Option<Arc<Value>>); 4]> =
            const { RefCell::new([(0, 0, None), (0, 0, None), (0, 0, None), (0, 0, None)]) };
        static NEXT_SLOT: Cell<usize> = const { Cell::new(0) };
    }
    CACHE.with(|cache| {
        {
            let slots = cache.borrow();
            for &(cached_epoch, cached_ver, ref val) in slots.iter() {
                if cached_epoch == epoch && cached_ver == version {
                    if let Some(arc) = val {
                        return Arc::clone(arc);
                    }
                }
            }
        }
        let arc = Arc::new(Value::Object(packet(fields)));
        let slot = NEXT_SLOT.with(|next| {
            let i = next.get();
            next.set((i + 1) & 3);
            i
        });
        cache.borrow_mut()[slot] = (epoch, version, Some(Arc::clone(&arc)));
        arc
    })
}

use crate::{chat::Chat, console::Level};
use serde_json::Value;
use toolbox_core::Dispatch;

pub const PACKET_NAME: &str = "S_NPC_RESISTANCE";
pub const DEF_SOURCE: &str = "uint64 gameId\nint32 physicalResistance\nint32 magicalResistance";

pub const KNOWN_OPCODES: &[(u32, u16)] = &[
    (376012, 61950),
    (385362, 38899),
    (386769, 36067),
    (387110, 59169),
    (387400, 25149),
    (387421, 52025),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProtocolInfo {
    pub ready: bool,
    pub opcode: Option<u16>,
    pub can_request_tooltip: bool,
}

pub fn known_opcode(protocol_version: u32) -> Option<u16> {
    KNOWN_OPCODES
        .iter()
        .find_map(|&(pv, code)| (pv == protocol_version).then_some(code))
}

pub fn install_protocol(dispatch: &mut Dispatch, settings: &Value, chat: &Chat) -> ProtocolInfo {
    let pv = dispatch.protocol_version;
    let mut opcode = dispatch.opcode_for_name(PACKET_NAME);

    if opcode.is_none() {
        let override_val = settings
            .get("customOpcodes")
            .and_then(|map| map.get(&pv.to_string()));
        let parsed_override = override_val
            .map(crate::js_number::number)
            .unwrap_or(f64::NAN);
        let candidate = if parsed_override.is_finite()
            && parsed_override.fract() == 0.0
            && parsed_override > 0.0
            && parsed_override <= f64::from(u16::MAX)
        {
            Some(parsed_override as u16)
        } else {
            known_opcode(pv)
        };

        let Some(candidate) = candidate else {
            chat.log_with_level(
                Level::Error,
                &format!(
                    "[Boss True Resistance] No {PACKET_NAME} opcode configured for protocol {pv}. Add customOpcodes[\"{pv}\"] in config.json."
                ),
            );
            return ProtocolInfo {
                ready: false,
                opcode: None,
                can_request_tooltip: false,
            };
        };

        if let Some(owner) = dispatch.name_for_opcode(candidate) {
            if owner != PACKET_NAME {
                chat.log_with_level(
                    Level::Error,
                    &format!(
                        "[Boss True Resistance] Refusing to bind {PACKET_NAME} to opcode {candidate}: already mapped to \"{owner}\"."
                    ),
                );
                return ProtocolInfo {
                    ready: false,
                    opcode: None,
                    can_request_tooltip: false,
                };
            }
        }

        dispatch.add_opcode(PACKET_NAME, candidate);
        opcode = Some(candidate);
    }

    if dispatch.definition_source(PACKET_NAME, 1).is_err() {
        if let Err(error) = dispatch.add_definition(PACKET_NAME, 1, DEF_SOURCE, false) {
            chat.log_with_level(
                Level::Error,
                &format!(
                    "[Boss True Resistance] Failed to register {PACKET_NAME} definition: {error:#}"
                ),
            );
            return ProtocolInfo {
                ready: false,
                opcode: None,
                can_request_tooltip: false,
            };
        }
    }

    let can_request_tooltip = dispatch
        .opcode_for_name("C_REQUEST_ABNORMALITY_TOOLTIP_VALUE")
        .is_some()
        && dispatch
            .opcode_for_name("S_ABNORMALITY_TOOLTIP_VALUE")
            .is_some()
        && dispatch
            .get_compiled_definition("C_REQUEST_ABNORMALITY_TOOLTIP_VALUE", None)
            .is_ok()
        && dispatch
            .get_compiled_definition("S_ABNORMALITY_TOOLTIP_VALUE", None)
            .is_ok();

    ProtocolInfo {
        ready: true,
        opcode,
        can_request_tooltip,
    }
}

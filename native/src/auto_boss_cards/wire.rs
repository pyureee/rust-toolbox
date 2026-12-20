use anyhow::{ensure, Result};
use toolbox_core::{compile_def_str, CompiledDefinition, Dispatch};

const SPECS: &[(&str, u16, &str)] = &[
    ("C_MOUNT_CARD", 52528, "uint64 gameId\nuint32 preset\nuint32 id"),
    ("C_UNMOUNT_CARD", 55337, "uint32 preset\nuint32 id"),
    ("C_ACTIVATE_CARD_COMBINE_LIST", 63188, "uint32 id"),
    ("C_DEACTIVATE_CARD_COMBINE_LIST", 34761, "uint32 id"),
    ("C_REQUEST_OTHERS_CARD_DATA_WITH_GAMEID", 55579, "uint64 gameId"),
    ("C_REQUEST_MY_ACTIVATE_CARD_COMBINE_LIST_DATA", 45149, ""),
    ("S_MOUNT_CARD", 38545, "uint32 preset\nuint32 id"),
    ("S_UNMOUNT_CARD", 49079, "uint32 preset\nuint32 id"),
    ("S_CARD_COLLECTION_BOOK_LEVEL_UP", 53078, "uint32 collectionLevel"),
    ("S_CHANGE_CARD_PRESET", 56506, "uint32 preset"),
    ("S_CARD_DATA_RESET", 56035, ""),
    ("S_ACTIVATE_CARD_COMBINE_LIST", 64967, "uint32 id"),
    ("S_DEACTIVATE_CARD_COMBINE_LIST", 27875, "uint32 id"),
    ("S_ACTIVATE_CARD_COMBINE_LIST_DATA", 27922,
        "ref combineList\nref name\nuint64 gameId\nstring name\narray combineList\n- uint32 id\n- uint32 level"),
    ("S_BOSS_GAGE_STACK_INFO", 40995,
        "uint64 gameId\nuint32 huntingZoneId\nuint32 templateId\nbyte unk1\nuint32 stacks\nuint32 stacksMax\nuint32 unk2\nuint32 unk3"),
    // Same definitions and field names used by the Asura Card Fusion port.
    ("S_CARD_DATA", 20604, include_str!("../../assets/card-fusion/376012/S_CARD_DATA.1.def")),
    ("S_REGISTER_CARD", 38933, include_str!("../../assets/card-fusion/376012/S_REGISTER_CARD.1.def")),
];

pub(super) fn bind(dispatch: &mut Dispatch) -> Result<()> {
    ensure!(
        dispatch.protocol_version == 376012,
        "Auto Boss Cards requires the Asura 376012 card protocol"
    );
    for &(name, code, source) in SPECS {
        ensure!(
            dispatch.opcode_for_name(name) == Some(code)
                && dispatch.name_for_opcode(code) == Some(name),
            "Unexpected opcode for {name}"
        );
        ensure!(
            !dispatch.has_packet_padding(name),
            "Unexpected padding for {name}"
        );
        let expected = compile_def_str(source, false)?;
        if dispatch.definition_source(name, 1).is_ok() {
            let (_, current) = dispatch.get_compiled_definition(name, Some(1))?;
            ensure!(
                matches!((&expected, current.as_ref()),
                (CompiledDefinition::Standard { fields: a, .. }, CompiledDefinition::Standard { fields: b, .. }) if a == b),
                "Incompatible definition for {name}"
            );
        }
    }
    for &(name, _, source) in SPECS {
        dispatch.add_definition(name, 1, source, false)?;
    }
    Ok(())
}

pub(super) const VERSIONED: &[&str] = &[
    "C_MOUNT_CARD",
    "C_UNMOUNT_CARD",
    "C_ACTIVATE_CARD_COMBINE_LIST",
    "C_DEACTIVATE_CARD_COMBINE_LIST",
    "S_MOUNT_CARD",
    "S_UNMOUNT_CARD",
    "S_CARD_COLLECTION_BOOK_LEVEL_UP",
    "S_CHANGE_CARD_PRESET",
    "S_CARD_DATA_RESET",
    "S_ACTIVATE_CARD_COMBINE_LIST",
    "S_DEACTIVATE_CARD_COMBINE_LIST",
    "S_ACTIVATE_CARD_COMBINE_LIST_DATA",
    "S_BOSS_GAGE_STACK_INFO",
    "S_CARD_DATA",
    "S_REGISTER_CARD",
];

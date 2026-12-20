use anyhow::{Context, Result, anyhow, bail};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

pub const MULT_INT16_TO_RAD: f64 = std::f64::consts::PI / (0x8000 as f64);
pub const MULT_RAD_TO_INT16: f64 = 1.0 / MULT_INT16_TO_RAD;

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Vec3 {
    pub x: f64,
    pub y: f64,
    pub z: f64,
}

impl Vec3 {
    pub fn new(x: f64, y: f64, z: f64) -> Self {
        Self { x, y, z }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkillId {
    pub npc: bool,
    pub kind: u8,
    pub hunting_zone_id: u16,
    pub id: u32,
    pub has_unk: bool,
    pub reserved: u32,
}

impl SkillId {
    pub fn from_u32(raw: u32) -> Self {
        let kind = ((raw >> 26) & 0xf) as u8;
        let npc = (raw & 0x4000_0000) != 0;
        let has_unk = false;
        let hunting_zone_id = if npc && kind == 1 {
            ((raw >> 16) & 0x3ff) as u16
        } else {
            0
        };
        let id = if npc && kind == 1 {
            raw & 0xffff
        } else {
            raw & 0x3ff_ffff
        };
        let reserved = if raw & 0x8000_0000 != 0 {0x7fff_ffff}else{0};
        Self {
            npc,
            kind,
            hunting_zone_id,
            id,
            has_unk,
            reserved,
        }
    }

    pub fn to_u32(self) -> u32 {
        let mut raw = if self.npc && self.kind == 1 {
            (self.id & 0xffff) | (((self.hunting_zone_id & 0x3ff) as u32) << 16)
        } else {
            self.id & 0x3ff_ffff
        };
        raw |= ((self.kind & 0xf) as u32) << 26;
        raw |= (self.npc as u32) << 30;
        raw |= (self.reserved & 0x1) << 31;
        raw
    }

    pub fn from_u64(raw: u64) -> Self {
        let kind = ((raw >> 28) & 0xf) as u8;
        let npc = (raw & 0x0000_0001_0000_0000) != 0;
        let has_unk = false; // Retained for existing Rust callers; absent in the installed API.
        let has_hunting_zone=npc&&kind==1;
        let hunting_zone_id = if has_hunting_zone {((raw >> 16) & 0xfff) as u16}else{0};
        let id = if has_hunting_zone {
            (raw & 0xffff) as u32
        } else {
            (raw & 0x0fff_ffff) as u32
        };
        let reserved = ((raw >> 33) as u32)&0x7fff_ffff;
        Self {
            npc,
            kind,
            hunting_zone_id,
            id,
            has_unk,
            reserved,
        }
    }

    pub fn to_u64(self) -> u64 {
        let mut raw: u64 = if self.npc && self.kind == 1 {
            ((self.id & 0xffff) as u64) | (((self.hunting_zone_id & 0xfff) as u64) << 16)
        } else {
            (self.id & 0x0fff_ffff) as u64
        };
        raw |= ((self.kind & 0xf) as u64) << 28;
        raw |= (self.npc as u64) << 32;
        raw |= ((self.reserved & 1) as u64) << 33;
        raw
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Customize {
    pub unk: u8,
    pub skin_color: u8,
    pub face_style: u8,
    pub face_decal: u8,
    pub hair_style: u8,
    pub hair_color: u8,
    pub voice: u8,
    pub tattoos: u8,
}

impl Customize {
    pub fn from_u64(raw: u64) -> Self {
        let bytes = raw.to_le_bytes();
        Self {
            unk: bytes[0],
            skin_color: bytes[1],
            face_style: bytes[2],
            face_decal: bytes[3],
            hair_style: bytes[4],
            hair_color: bytes[5],
            voice: bytes[6],
            tattoos: bytes[7],
        }
    }

    pub fn to_u64(self) -> u64 {
        u64::from_le_bytes([
            self.unk,
            self.skin_color,
            self.face_style,
            self.face_decal,
            self.hair_style,
            self.hair_color,
            self.voice,
            self.tattoos,
        ])
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum FieldValue {
    Bool(bool),
    Byte(u8),
    Int16(i16),
    UInt16(u16),
    Int32(i32),
    UInt32(u32),
    Int64(i64),
    UInt64(u64),
    Float(f32),
    Double(f64),
    Angle(f64),
    Vec3(Vec3),
    Vec3fa(Vec3),
    SkillId32(SkillId),
    SkillId(SkillId),
    Customize(Customize),
    String(String),
    Bytes(Vec<u8>),
    Object(BTreeMap<String, FieldValue>),
    Array(Vec<FieldValue>),
}

impl FieldValue {
    pub fn as_object(&self) -> Option<&BTreeMap<String, FieldValue>> {
        match self {
            FieldValue::Object(map) => Some(map),
            _ => None,
        }
    }

    pub fn as_object_mut(&mut self) -> Option<&mut BTreeMap<String, FieldValue>> {
        match self {
            FieldValue::Object(map) => Some(map),
            _ => None,
        }
    }

    pub fn as_u64(&self) -> Option<u64> {
        match self {
            FieldValue::UInt64(n) => Some(*n),
            FieldValue::Int64(n) => Some(*n as u64),
            FieldValue::UInt32(n) => Some(*n as u64),
            FieldValue::Int32(n) => Some(*n as u64),
            FieldValue::UInt16(n) => Some(*n as u64),
            FieldValue::Int16(n) => Some(*n as u64),
            FieldValue::Byte(n) => Some(*n as u64),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum CompiledFieldType {
    RefArray,
    RefBytes,
    RefString,
    Bool,
    Byte,
    Int16,
    UInt16,
    Int32,
    UInt32,
    Int64,
    UInt64,
    Float,
    Double,
    Angle,
    Vec3,
    Vec3fa,
    SkillId32,
    SkillId,
    Customize,
    String,
    Bytes,
    Object(Vec<(String, CompiledFieldType)>),
    Array {
        subtype: Option<Box<CompiledFieldType>>,
        fields: Vec<(String, CompiledFieldType)>,
        flags: Vec<String>,
    },
}

#[derive(Debug, Clone)]
pub enum CompiledDefinition {
    Standard {
        fields: Vec<(String, CompiledFieldType)>,
        has_padding: bool,
        has_refs: bool,
        has_interleaved: bool,
        fixed_wire_size: usize,
        flat_write_eligible: bool,
        flat: Option<Arc<FlatLayout>>,
        plan: CodecPlan,
    },
    ChangeEquipPreset1 {
        has_padding: bool,
    },
}
impl CompiledDefinition {
    #[inline]
    pub fn flat_layout(&self) -> Option<&Arc<FlatLayout>> {
        match self {
            CompiledDefinition::Standard { flat, .. } => flat.as_ref(),
            CompiledDefinition::ChangeEquipPreset1 { .. } => None,
        }
    }
}

#[inline]
fn pod_size(ty: &CompiledFieldType) -> Option<usize> {
    use CompiledFieldType::*;
    Some(match ty {
        Bool | Byte => 1,
        Int16 | UInt16 | Angle => 2,
        Int32 | UInt32 | Float | SkillId32 => 4,
        Int64 | UInt64 | Double | SkillId | Customize => 8,
        Vec3 | Vec3fa => 12,
        _ => return None,
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FlatFieldKind {
    Bool,
    Byte,
    Int16,
    UInt16,
    Int32,
    UInt32,
    Int64,
    UInt64,
    Float,
    Double,
    Angle,
    Vec3,
    Vec3fa,
    SkillId32,
    SkillId,
    Customize,
}
impl FlatFieldKind {
    fn from_compiled(ty: &CompiledFieldType) -> Option<Self> {
        Some(match ty {
            CompiledFieldType::Bool => Self::Bool,
            CompiledFieldType::Byte => Self::Byte,
            CompiledFieldType::Int16 => Self::Int16,
            CompiledFieldType::UInt16 => Self::UInt16,
            CompiledFieldType::Int32 => Self::Int32,
            CompiledFieldType::UInt32 => Self::UInt32,
            CompiledFieldType::Int64 => Self::Int64,
            CompiledFieldType::UInt64 => Self::UInt64,
            CompiledFieldType::Float => Self::Float,
            CompiledFieldType::Double => Self::Double,
            CompiledFieldType::Angle => Self::Angle,
            CompiledFieldType::Vec3 => Self::Vec3,
            CompiledFieldType::Vec3fa => Self::Vec3fa,
            CompiledFieldType::SkillId32 => Self::SkillId32,
            CompiledFieldType::SkillId => Self::SkillId,
            CompiledFieldType::Customize => Self::Customize,
            _ => return None,
        })
    }
    fn to_compiled(self) -> CompiledFieldType {
        match self {
            Self::Bool => CompiledFieldType::Bool,
            Self::Byte => CompiledFieldType::Byte,
            Self::Int16 => CompiledFieldType::Int16,
            Self::UInt16 => CompiledFieldType::UInt16,
            Self::Int32 => CompiledFieldType::Int32,
            Self::UInt32 => CompiledFieldType::UInt32,
            Self::Int64 => CompiledFieldType::Int64,
            Self::UInt64 => CompiledFieldType::UInt64,
            Self::Float => CompiledFieldType::Float,
            Self::Double => CompiledFieldType::Double,
            Self::Angle => CompiledFieldType::Angle,
            Self::Vec3 => CompiledFieldType::Vec3,
            Self::Vec3fa => CompiledFieldType::Vec3fa,
            Self::SkillId32 => CompiledFieldType::SkillId32,
            Self::SkillId => CompiledFieldType::SkillId,
            Self::Customize => CompiledFieldType::Customize,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FlatField {
    offset: usize,
    kind: FlatFieldKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FlatArray {
    ref_offset: usize,
    elem_size: Option<usize>,
    subtype_kind: Option<FlatFieldKind>,
}

/// Precompiled offsets for fixed fields. Pointer-bearing or ambiguous schemas
/// can always use the ordinary parser. Trailing pure-POD arrays are validated
/// in-place without allocating; non-trailing arrays require count == 0.
#[derive(Debug)]
pub struct FlatLayout {
    fields: HashMap<String, FlatField>,
    arrays: Vec<(String, FlatArray)>,
    array_fields: HashMap<(String, String), (FlatArray, FlatField)>,
    end: usize,
}
#[derive(Clone, Copy)]
pub struct FlatReader<'a> {
    layout: &'a FlatLayout,
    bytes: &'a [u8],
}
impl FlatLayout {
    pub fn compile(def: &CompiledDefinition) -> Option<Self> {
        let CompiledDefinition::Standard {
            fields,
            has_padding,
            has_interleaved: false,
            ..
        } = def
        else {
            return None;
        };
        Self::compile_fields(fields, *has_padding)
    }
    fn compile_fields(fields: &[(String, CompiledFieldType)], has_padding: bool) -> Option<Self> {
        let mut layout = Self {
            fields: HashMap::new(),
            arrays: Vec::new(),
            array_fields: HashMap::new(),
            end: if has_padding { 12 } else { 4 },
        };
        let mut seen_array = false;
        fn visit(
            layout: &mut FlatLayout,
            seen_array: &mut bool,
            fields: &[(String, CompiledFieldType)],
            prefix: &str,
        ) -> Option<()> {
            use CompiledFieldType::*;
            for (name, ty) in fields {
                let path = if prefix.is_empty() {
                    name.clone()
                } else {
                    format!("{prefix}{name}")
                };
                match ty {
                    RefArray => {
                        if *seen_array {
                            for (_, arr) in &mut layout.arrays {
                                arr.elem_size = None;
                            }
                        }
                        layout.arrays.push((
                            path,
                            FlatArray {
                                ref_offset: layout.end,
                                elem_size: None,
                                subtype_kind: None,
                            },
                        ));
                        layout.end += 4;
                    }
                    Object(children) => {
                        visit(layout, seen_array, children, &format!("{path}."))?;
                    }
                    Array {
                        subtype,
                        fields: sub_fields,
                        ..
                    } => {
                        let idx = layout.arrays.iter().position(|(p, _)| p == &path)?;
                        let (elem_size, subtype_kind) = if let Some(st) = subtype {
                            (pod_size(st), FlatFieldKind::from_compiled(st))
                        } else {
                            let (sub_refs, sub_interleaved, fixed) = analyze_fields(sub_fields);
                            ((!sub_refs && !sub_interleaved).then_some(fixed), None)
                        };
                        layout.arrays[idx].1.elem_size = elem_size;
                        layout.arrays[idx].1.subtype_kind = subtype_kind;
                        let arr_meta = layout.arrays[idx].1;
                        if elem_size.is_some() && subtype.is_none() {
                            let mut sub_off = 0usize;
                            for (sub_name, sub_ty) in sub_fields {
                                if let (Some(sz), Some(kind)) =
                                    (pod_size(sub_ty), FlatFieldKind::from_compiled(sub_ty))
                                {
                                    layout.array_fields.insert(
                                        (path.clone(), sub_name.clone()),
                                        (
                                            arr_meta,
                                            FlatField {
                                                offset: sub_off,
                                                kind,
                                            },
                                        ),
                                    );
                                    sub_off += sz;
                                } else {
                                    break;
                                }
                            }
                        }
                        *seen_array = true;
                    }
                    RefString | RefBytes | String | Bytes => return None,
                    _ => {
                        if *seen_array {
                            for (_, arr) in &mut layout.arrays {
                                arr.elem_size = None;
                            }
                        }
                        let size = pod_size(ty)?;
                        let kind = FlatFieldKind::from_compiled(ty)?;
                        if layout
                            .fields
                            .insert(
                                path,
                                FlatField {
                                    offset: layout.end,
                                    kind,
                                },
                            )
                            .is_some()
                        {
                            return None;
                        }
                        layout.end += size;
                    }
                }
            }
            Some(())
        }
        visit(&mut layout, &mut seen_array, fields, "")?;
        // Sync updated elem_size into array_fields if a subsequent field invalidated trailing status.
        for ((arr_path, _), (arr_meta, _)) in &mut layout.array_fields {
            if let Some((_, actual)) = layout.arrays.iter().find(|(p, _)| p == arr_path) {
                *arr_meta = *actual;
            }
        }
        layout.fields.shrink_to_fit();
        layout.arrays.shrink_to_fit();
        layout.array_fields.shrink_to_fit();
        Some(layout)
    }
    #[inline]
    pub fn field(&self, name: &str) -> Option<FlatField> {
        self.fields.get(name).copied()
    }
    #[inline]
    pub fn array(&self, name: &str) -> Option<FlatArray> {
        self.arrays
            .iter()
            .find(|(p, _)| p == name)
            .map(|(_, a)| *a)
    }
    #[inline]
    pub fn array_field(&self, array: &str, field: &str) -> Option<(FlatArray, FlatField)> {
        self.array_fields
            .iter()
            .find(|((a, f), _)| a == array && f == field)
            .map(|(_, v)| *v)
    }
    #[inline]
    pub fn reader<'a>(&'a self, bytes: &'a [u8]) -> Option<FlatReader<'a>> {
        if bytes.len() < self.end {
            return None;
        }
        for (_, arr) in &self.arrays {
            let count =
                u16::from_le_bytes([bytes[arr.ref_offset], bytes[arr.ref_offset + 1]]) as usize;
            if count == 0 {
                continue;
            }
            let elem_size = arr.elem_size?;
            let mut cur =
                u16::from_le_bytes([bytes[arr.ref_offset + 2], bytes[arr.ref_offset + 3]]) as usize;
            for _ in 0..count {
                let end = cur.checked_add(4 + elem_size)?;
                if end > bytes.len() {
                    return None;
                }
                cur = u16::from_le_bytes([bytes[cur + 2], bytes[cur + 3]]) as usize;
            }
        }
        Some(FlatReader {
            layout: self,
            bytes,
        })
    }
}
impl FlatReader<'_> {
    #[inline]
    pub fn get(&self, name: &str) -> Option<FieldValue> {
        self.read_field(self.layout.field(name)?)
    }
    #[inline]
    pub fn read_field(&self, field: FlatField) -> Option<FieldValue> {
        let mut pos = field.offset;
        read_pod(self.bytes, &mut pos, &field.kind.to_compiled()).ok()
    }
    #[inline]
    pub fn read_u64(&self, field: FlatField) -> Option<u64> {
        let b = self.bytes;
        let p = field.offset;
        Some(match field.kind {
            FlatFieldKind::UInt64 => u64::from_le_bytes(b[p..p + 8].try_into().ok()?),
            FlatFieldKind::Int64 => i64::from_le_bytes(b[p..p + 8].try_into().ok()?) as u64,
            FlatFieldKind::UInt32 => u64::from(u32::from_le_bytes(b[p..p + 4].try_into().ok()?)),
            FlatFieldKind::Int32 => i32::from_le_bytes(b[p..p + 4].try_into().ok()?) as u64,
            FlatFieldKind::UInt16 => u64::from(u16::from_le_bytes([b[p], b[p + 1]])),
            FlatFieldKind::Int16 => i16::from_le_bytes([b[p], b[p + 1]]) as u64,
            FlatFieldKind::Byte => u64::from(b[p]),
            _ => return None,
        })
    }
    #[inline]
    pub fn read_u32(&self, field: FlatField) -> Option<u32> {
        self.read_u64(field).map(|v| v as u32)
    }
    #[inline]
    pub fn read_i32(&self, field: FlatField) -> Option<i32> {
        let b = self.bytes;
        let p = field.offset;
        Some(match field.kind {
            FlatFieldKind::Int32 => i32::from_le_bytes(b[p..p + 4].try_into().ok()?),
            FlatFieldKind::UInt32 => u32::from_le_bytes(b[p..p + 4].try_into().ok()?) as i32,
            FlatFieldKind::Int16 => i32::from(i16::from_le_bytes([b[p], b[p + 1]])),
            FlatFieldKind::UInt16 => i32::from(u16::from_le_bytes([b[p], b[p + 1]])),
            FlatFieldKind::Byte => i32::from(b[p]),
            FlatFieldKind::Int64 => i64::from_le_bytes(b[p..p + 8].try_into().ok()?) as i32,
            FlatFieldKind::UInt64 => u64::from_le_bytes(b[p..p + 8].try_into().ok()?) as i32,
            _ => return None,
        })
    }
    #[inline]
    pub fn read_i64(&self, field: FlatField) -> Option<i64> {
        let b = self.bytes;
        let p = field.offset;
        Some(match field.kind {
            FlatFieldKind::Int64 => i64::from_le_bytes(b[p..p + 8].try_into().ok()?),
            FlatFieldKind::UInt64 => u64::from_le_bytes(b[p..p + 8].try_into().ok()?) as i64,
            FlatFieldKind::Int32 => i64::from(i32::from_le_bytes(b[p..p + 4].try_into().ok()?)),
            FlatFieldKind::UInt32 => i64::from(u32::from_le_bytes(b[p..p + 4].try_into().ok()?)),
            FlatFieldKind::Int16 => i64::from(i16::from_le_bytes([b[p], b[p + 1]])),
            FlatFieldKind::UInt16 => i64::from(u16::from_le_bytes([b[p], b[p + 1]])),
            FlatFieldKind::Byte => i64::from(b[p]),
            _ => return None,
        })
    }
    #[inline]
    pub fn read_bool(&self, field: FlatField) -> Option<bool> {
        match field.kind {
            FlatFieldKind::Bool => Some(self.bytes[field.offset] != 0),
            _ => None,
        }
    }
    #[inline]
    pub fn read_f64(&self, field: FlatField) -> Option<f64> {
        let b = self.bytes;
        let p = field.offset;
        Some(match field.kind {
            FlatFieldKind::Angle => {
                f64::from(i16::from_le_bytes([b[p], b[p + 1]])) * MULT_INT16_TO_RAD
            }
            FlatFieldKind::Double => f64::from_le_bytes(b[p..p + 8].try_into().ok()?),
            FlatFieldKind::Float => f64::from(f32::from_le_bytes(b[p..p + 4].try_into().ok()?)),
            FlatFieldKind::Int32 => f64::from(i32::from_le_bytes(b[p..p + 4].try_into().ok()?)),
            FlatFieldKind::UInt32 => f64::from(u32::from_le_bytes(b[p..p + 4].try_into().ok()?)),
            FlatFieldKind::Int16 => f64::from(i16::from_le_bytes([b[p], b[p + 1]])),
            FlatFieldKind::UInt16 => f64::from(u16::from_le_bytes([b[p], b[p + 1]])),
            FlatFieldKind::Byte => f64::from(b[p]),
            FlatFieldKind::Int64 => i64::from_le_bytes(b[p..p + 8].try_into().ok()?) as f64,
            FlatFieldKind::UInt64 => u64::from_le_bytes(b[p..p + 8].try_into().ok()?) as f64,
            _ => return None,
        })
    }
    #[inline]
    pub fn read_vec3(&self, field: FlatField) -> Option<Vec3> {
        let b = self.bytes;
        let p = field.offset;
        let x = f32::from_le_bytes(b[p..p + 4].try_into().ok()?);
        let y = f32::from_le_bytes(b[p + 4..p + 8].try_into().ok()?);
        let z = f32::from_le_bytes(b[p + 8..p + 12].try_into().ok()?);
        match field.kind {
            FlatFieldKind::Vec3 => Some(Vec3 {
                x: f64::from(x),
                y: f64::from(y),
                z: f64::from(z),
            }),
            FlatFieldKind::Vec3fa => Some(Vec3 {
                x: f64::from(x) * MULT_INT16_TO_RAD,
                y: f64::from(y) * MULT_INT16_TO_RAD,
                z: f64::from(z) * MULT_INT16_TO_RAD,
            }),
            _ => None,
        }
    }
    #[inline]
    pub fn read_skill(&self, field: FlatField) -> Option<SkillId> {
        let b = self.bytes;
        let p = field.offset;
        match field.kind {
            FlatFieldKind::SkillId => {
                Some(SkillId::from_u64(u64::from_le_bytes(b[p..p + 8].try_into().ok()?)))
            }
            FlatFieldKind::SkillId32 => {
                Some(SkillId::from_u32(u32::from_le_bytes(b[p..p + 4].try_into().ok()?)))
            }
            _ => None,
        }
    }
    #[inline]
    pub fn array_len(&self, array: FlatArray) -> usize {
        u16::from_le_bytes([
            self.bytes[array.ref_offset],
            self.bytes[array.ref_offset + 1],
        ]) as usize
    }
    #[inline]
    pub fn array_first_vec3(&self, array: FlatArray) -> Option<Vec3> {
        if self.array_len(array) == 0 {
            return None;
        }
        let kind = array.subtype_kind?;
        if !matches!(kind, FlatFieldKind::Vec3 | FlatFieldKind::Vec3fa) {
            return None;
        }
        let cur = u16::from_le_bytes([
            self.bytes[array.ref_offset + 2],
            self.bytes[array.ref_offset + 3],
        ]) as usize;
        self.read_vec3(FlatField {
            offset: cur + 4,
            kind,
        })
    }
    #[inline]
    pub fn array_first_i32(&self, array: FlatArray, field: FlatField) -> Option<i32> {
        if self.array_len(array) == 0 {
            return None;
        }
        let elem_size = array.elem_size?;
        if field.offset + 4 > elem_size {
            return None;
        }
        let cur = u16::from_le_bytes([
            self.bytes[array.ref_offset + 2],
            self.bytes[array.ref_offset + 3],
        ]) as usize;
        let p = cur + 4 + field.offset;
        match field.kind {
            FlatFieldKind::Int32 => Some(i32::from_le_bytes(self.bytes[p..p + 4].try_into().ok()?)),
            FlatFieldKind::UInt32 => {
                Some(u32::from_le_bytes(self.bytes[p..p + 4].try_into().ok()?) as i32)
            }
            _ => None,
        }
    }
}

#[derive(Debug, Clone)]
pub struct CodecPlan {
    ref_slots: usize,
    steps: Vec<CodecStep>,
    encode_steps: Vec<EncodeStep>,
    invalid_interleaved: bool,
}

#[derive(Debug, Clone)]
enum CodecStep {
    RefArray {
        slot: u16,
    },
    RefBytes {
        slot: u16,
    },
    RefString {
        slot: u16,
    },
    String {
        name: String,
        slot: u16,
    },
    Bytes {
        name: String,
        slot: u16,
    },
    Object {
        name: String,
        steps: Vec<CodecStep>,
    },
    Array {
        name: String,
        slot: u16,
        subtype: Option<Box<CompiledFieldType>>,
        steps: Vec<CodecStep>,
    },
    Pod {
        name: String,
        ty: CompiledFieldType,
    },
}

#[derive(Debug, Clone)]
struct InterleavedArrayPlan {
    name: String,
    slot: u16,
    subtype: Option<Box<CompiledFieldType>>,
    steps: Vec<EncodeStep>,
    invalid_interleaved: bool,
}

#[derive(Debug, Clone)]
enum EncodeStep {
    RefArray {
        slot: u16,
        path: Box<[String]>,
    },
    RefBytes {
        slot: u16,
        path: Box<[String]>,
    },
    RefString {
        slot: u16,
    },
    String {
        name: String,
        slot: u16,
    },
    Bytes {
        name: String,
        slot: u16,
    },
    Object {
        name: String,
        steps: Vec<EncodeStep>,
        invalid_interleaved: bool,
    },
    Array {
        name: String,
        slot: u16,
        subtype: Option<Box<CompiledFieldType>>,
        steps: Vec<EncodeStep>,
        invalid_interleaved: bool,
    },
    InterleavedGroup {
        arrays: Vec<InterleavedArrayPlan>,
    },
    Pod {
        name: String,
        ty: CompiledFieldType,
    },
}

fn assign_ref_slot(
    slot_map: &mut HashMap<String, u16>,
    prefix: &str,
    name: &str,
) -> Result<u16> {
    let full = join_real(prefix, name);
    if let Some(&slot) = slot_map.get(&full) {
        return Ok(slot);
    }
    let slot = u16::try_from(slot_map.len()).map_err(|_| anyhow!("Too many ref fields in .def"))?;
    slot_map.insert(full, slot);
    Ok(slot)
}

fn build_decode_steps(
    fields: &[(String, CompiledFieldType)],
    prefix: &str,
    slot_map: &mut HashMap<String, u16>,
) -> Result<Vec<CodecStep>> {
    let mut steps = Vec::with_capacity(fields.len());
    for (name, ty) in fields {
        let step = match ty {
            CompiledFieldType::RefArray => CodecStep::RefArray {
                slot: assign_ref_slot(slot_map, prefix, name)?,
            },
            CompiledFieldType::RefBytes => CodecStep::RefBytes {
                slot: assign_ref_slot(slot_map, prefix, name)?,
            },
            CompiledFieldType::RefString => CodecStep::RefString {
                slot: assign_ref_slot(slot_map, prefix, name)?,
            },
            CompiledFieldType::String => CodecStep::String {
                name: name.clone(),
                slot: assign_ref_slot(slot_map, prefix, name)?,
            },
            CompiledFieldType::Bytes => CodecStep::Bytes {
                name: name.clone(),
                slot: assign_ref_slot(slot_map, prefix, name)?,
            },
            CompiledFieldType::Object(sub_fields) => {
                let full = join_real(prefix, name);
                CodecStep::Object {
                    name: name.clone(),
                    steps: build_decode_steps(sub_fields, &full, slot_map)?,
                }
            }
            CompiledFieldType::Array {
                subtype,
                fields: sub_fields,
                ..
            } => {
                let slot = assign_ref_slot(slot_map, prefix, name)?;
                let full = join_real(prefix, name);
                CodecStep::Array {
                    name: name.clone(),
                    slot,
                    subtype: subtype.clone(),
                    steps: if subtype.is_some() {
                        Vec::new()
                    } else {
                        build_decode_steps(sub_fields, &full, slot_map)?
                    },
                }
            }
            pod => CodecStep::Pod {
                name: name.clone(),
                ty: pod.clone(),
            },
        };
        steps.push(step);
    }
    Ok(steps)
}

fn build_encode_steps(
    fields: &[(String, CompiledFieldType)],
    prefix: &str,
    slot_map: &mut HashMap<String, u16>,
) -> Result<(Vec<EncodeStep>, bool)> {
    let mut invalid_interleaved = false;
    let mut interleaved_indices: Vec<usize> = Vec::new();
    let mut prev_interleaved: Option<usize> = None;
    for (idx, (_, ty)) in fields.iter().enumerate() {
        if let CompiledFieldType::Array { flags, .. } = ty {
            if flags.iter().any(|f| f == "interleaved") {
                if let Some(prev) = prev_interleaved {
                    if prev + 1 != idx {
                        invalid_interleaved = true;
                    }
                }
                prev_interleaved = Some(idx);
                interleaved_indices.push(idx);
            }
        }
    }

    let mut steps = Vec::with_capacity(fields.len());
    let first_interleaved = interleaved_indices.first().copied();
    for (idx, (name, ty)) in fields.iter().enumerate() {
        if !interleaved_indices.is_empty() && interleaved_indices.contains(&idx) {
            if Some(idx) != first_interleaved {
                continue;
            }
            let mut arrays = Vec::with_capacity(interleaved_indices.len());
            for &i in &interleaved_indices {
                let (iname, ity) = &fields[i];
                let CompiledFieldType::Array {
                    subtype,
                    fields: sub_fields,
                    ..
                } = ity
                else {
                    unreachable!()
                };
                let slot = assign_ref_slot(slot_map, prefix, iname)?;
                let full = join_real(prefix, iname);
                let (sub_steps, sub_invalid) = if subtype.is_some() {
                    (Vec::new(), false)
                } else {
                    build_encode_steps(sub_fields, &full, slot_map)?
                };
                arrays.push(InterleavedArrayPlan {
                    name: iname.clone(),
                    slot,
                    subtype: subtype.clone(),
                    steps: sub_steps,
                    invalid_interleaved: sub_invalid,
                });
            }
            steps.push(EncodeStep::InterleavedGroup { arrays });
            continue;
        }

        let step = match ty {
            CompiledFieldType::RefArray => EncodeStep::RefArray {
                slot: assign_ref_slot(slot_map, prefix, name)?,
                path: name.split('.').map(str::to_owned).collect(),
            },
            CompiledFieldType::RefBytes => EncodeStep::RefBytes {
                slot: assign_ref_slot(slot_map, prefix, name)?,
                path: name.split('.').map(str::to_owned).collect(),
            },
            CompiledFieldType::RefString => EncodeStep::RefString {
                slot: assign_ref_slot(slot_map, prefix, name)?,
            },
            CompiledFieldType::String => EncodeStep::String {
                name: name.clone(),
                slot: assign_ref_slot(slot_map, prefix, name)?,
            },
            CompiledFieldType::Bytes => EncodeStep::Bytes {
                name: name.clone(),
                slot: assign_ref_slot(slot_map, prefix, name)?,
            },
            CompiledFieldType::Object(sub_fields) => {
                let full = join_real(prefix, name);
                let (sub_steps, sub_invalid) = build_encode_steps(sub_fields, &full, slot_map)?;
                EncodeStep::Object {
                    name: name.clone(),
                    steps: sub_steps,
                    invalid_interleaved: sub_invalid,
                }
            }
            CompiledFieldType::Array {
                subtype,
                fields: sub_fields,
                ..
            } => {
                let slot = assign_ref_slot(slot_map, prefix, name)?;
                let full = join_real(prefix, name);
                let (sub_steps, sub_invalid) = if subtype.is_some() {
                    (Vec::new(), false)
                } else {
                    build_encode_steps(sub_fields, &full, slot_map)?
                };
                EncodeStep::Array {
                    name: name.clone(),
                    slot,
                    subtype: subtype.clone(),
                    steps: sub_steps,
                    invalid_interleaved: sub_invalid,
                }
            }
            pod => EncodeStep::Pod {
                name: name.clone(),
                ty: pod.clone(),
            },
        };
        steps.push(step);
    }
    Ok((steps, invalid_interleaved))
}

fn build_codec_plan(
    fields: &[(String, CompiledFieldType)],
    has_refs: bool,
    has_interleaved: bool,
) -> Result<CodecPlan> {
    if !has_refs && !has_interleaved {
        return Ok(CodecPlan {
            ref_slots: 0,
            steps: Vec::new(),
            encode_steps: Vec::new(),
            invalid_interleaved: false,
        });
    }
    let mut slot_map = HashMap::new();
    let steps = build_decode_steps(fields, "", &mut slot_map)?;
    let (encode_steps, invalid_interleaved) = build_encode_steps(fields, "", &mut slot_map)?;
    Ok(CodecPlan {
        ref_slots: slot_map.len(),
        steps,
        encode_steps,
        invalid_interleaved,
    })
}

enum RefSlots<T: Copy> {
    Inline([T; 32]),
    Heap(Vec<T>),
}

impl<T: Copy> RefSlots<T> {
    #[inline]
    fn new(len: usize, fill: T) -> Self {
        if len <= 32 {
            Self::Inline([fill; 32])
        } else {
            Self::Heap(vec![fill; len])
        }
    }

    #[inline]
    fn get(&self, slot: u16) -> T {
        let idx = slot as usize;
        match self {
            Self::Inline(arr) => arr[idx],
            Self::Heap(vec) => vec[idx],
        }
    }

    #[inline]
    fn set(&mut self, slot: u16, value: T) {
        let idx = slot as usize;
        match self {
            Self::Inline(arr) => arr[idx] = value,
            Self::Heap(vec) => vec[idx] = value,
        }
    }
}

fn analyze_fields(fields: &[(String, CompiledFieldType)]) -> (bool, bool, usize) {
    let mut has_refs = false;
    let mut has_interleaved = false;
    let mut fixed = 0usize;
    for (_, ty) in fields {
        match ty {
            CompiledFieldType::RefArray | CompiledFieldType::RefBytes => {
                has_refs = true;
                fixed += 4;
            }
            CompiledFieldType::RefString => {
                has_refs = true;
                fixed += 2;
            }
            CompiledFieldType::Bool | CompiledFieldType::Byte => fixed += 1,
            CompiledFieldType::Int16 | CompiledFieldType::UInt16 | CompiledFieldType::Angle => {
                fixed += 2
            }
            CompiledFieldType::Int32
            | CompiledFieldType::UInt32
            | CompiledFieldType::Float
            | CompiledFieldType::SkillId32 => fixed += 4,
            CompiledFieldType::Int64
            | CompiledFieldType::UInt64
            | CompiledFieldType::Double
            | CompiledFieldType::SkillId
            | CompiledFieldType::Customize => fixed += 8,
            CompiledFieldType::Vec3 | CompiledFieldType::Vec3fa => fixed += 12,
            CompiledFieldType::String | CompiledFieldType::Bytes => {
                has_refs = true;
            }
            CompiledFieldType::Object(sub) => {
                let (r, i, s) = analyze_fields(sub);
                has_refs |= r;
                has_interleaved |= i;
                fixed += s;
            }
            CompiledFieldType::Array { flags, fields: sub, .. } => {
                has_refs = true;
                if flags.iter().any(|f| f == "interleaved") {
                    has_interleaved = true;
                }
                let (_, i, _) = analyze_fields(sub);
                has_interleaved |= i;
            }
        }
    }
    (has_refs, has_interleaved, fixed)
}

#[derive(Debug, Clone)]
struct RawAstGroup {
    group_type: String, // "root", "object", "array"
    subtype: Option<String>,
    flags: Vec<String>,
    meta: Vec<(String, RawAstNode)>,
    items: Vec<(String, RawAstNode)>,
}

#[derive(Debug, Clone)]
enum RawAstNode {
    Scalar(String),
    Group(RawAstGroup),
}

fn push_meta_at_path(root: &mut RawAstGroup, group_path: &[usize], kp: String, meta_type: &str) {
    // Walk down `group_path`, find the deepest non-"object" ancestor ("root" or "array"), and push to its `meta`.
    let mut non_object_depth = 0usize;
    let mut cur = &*root;
    for (idx, &child_pos) in group_path.iter().enumerate() {
        if let RawAstNode::Group(g) = &cur.items[child_pos].1 {
            if g.group_type != "object" {
                non_object_depth = idx + 1;
            }
            cur = g;
        }
    }

    let target = group_mut_at(root, &group_path[..non_object_depth]);
    target
        .meta
        .push((kp, RawAstNode::Scalar(meta_type.to_string())));
}

fn compute_key_path(root: &RawAstGroup, group_path: &[usize], key: &str) -> String {
    let mut parts = vec![key.to_string()];
    for i in (0..group_path.len()).rev() {
        let mut cur = root;
        for &pos in &group_path[..i] {
            if let RawAstNode::Group(g) = &cur.items[pos].1 {
                cur = g;
            }
        }
        let (ref name, ref node) = cur.items[group_path[i]];
        if let RawAstNode::Group(g) = node {
            if g.group_type == "object" {
                parts.insert(0, name.clone());
            } else {
                break;
            }
        }
    }
    parts.join(".")
}

fn group_mut_at<'a>(root: &'a mut RawAstGroup, group_path: &[usize]) -> &'a mut RawAstGroup {
    match group_path.split_first() {
        None => root,
        Some((&pos, rest)) => match &mut root.items[pos].1 {
            RawAstNode::Group(g) => group_mut_at(g, rest),
            RawAstNode::Scalar(_) => unreachable!("group_path must point to a Group"),
        },
    }
}

fn link_meta_types_recursive(
    root: &mut RawAstGroup,
    group_path: &[usize],
) -> Result<()> {
    let len = {
        let g = group_mut_at(root, group_path);
        g.items.len()
    };
    for i in 0..len {
        let (key, ref_type_opt, is_group) = {
            let g = group_mut_at(root, group_path);
            let (ref k, ref node) = g.items[i];
            let rt = match node {
                RawAstNode::Scalar(s) => match s.as_str() {
                    "array" => Some("refArray"),
                    "bytes" => Some("refBytes"),
                    "string" => Some("refString"),
                    _ => None,
                },
                RawAstNode::Group(sub) => match sub.group_type.as_str() {
                    "array" => Some("refArray"),
                    _ => None,
                },
            };
            (k.clone(), rt, matches!(node, RawAstNode::Group(_)))
        };

        if let Some(ref_type) = ref_type_opt {
            let kp = compute_key_path(root, group_path, &key);
            // Find the enclosing non-object group
            let mut non_object_depth = 0usize;
            {
                let mut cur = &*root;
                for (idx, &pos) in group_path.iter().enumerate() {
                    if let RawAstNode::Group(g) = &cur.items[pos].1 {
                        if g.group_type != "object" {
                            non_object_depth = idx + 1;
                        }
                        cur = g;
                    }
                }
            }
            let target = group_mut_at(root, &group_path[..non_object_depth]);
            let mut found = false;
            for (rk, rnode) in &mut target.items {
                if *rk == kp {
                    if let RawAstNode::Scalar(s) = rnode {
                        if s == "ref" || s == "refArray" || s == "refBytes" || s == "refString" {
                            *s = ref_type.to_string();
                            found = true;
                            break;
                        }
                    }
                }
            }
            if !found {
                bail!("No reference specified for field \"{}\"", kp);
            }
        }

        if is_group {
            let mut next_path = group_path.to_vec();
            next_path.push(i);
            link_meta_types_recursive(root, &next_path)?;
        }
    }
    Ok(())
}

fn parse_scalar_type(name: &str) -> Result<CompiledFieldType> {
    Ok(match name {
        "refArray" => CompiledFieldType::RefArray,
        "refBytes" => CompiledFieldType::RefBytes,
        "refString" => CompiledFieldType::RefString,
        "bool" => CompiledFieldType::Bool,
        "byte" => CompiledFieldType::Byte,
        "int16" => CompiledFieldType::Int16,
        "uint16" => CompiledFieldType::UInt16,
        "int32" => CompiledFieldType::Int32,
        "uint32" => CompiledFieldType::UInt32,
        "int64" => CompiledFieldType::Int64,
        "uint64" => CompiledFieldType::UInt64,
        "float" => CompiledFieldType::Float,
        "double" => CompiledFieldType::Double,
        "angle" => CompiledFieldType::Angle,
        "vec3" => CompiledFieldType::Vec3,
        "vec3fa" => CompiledFieldType::Vec3fa,
        "skillid32" => CompiledFieldType::SkillId32,
        "skillid" => CompiledFieldType::SkillId,
        "customize" => CompiledFieldType::Customize,
        "string" => CompiledFieldType::String,
        "bytes" => CompiledFieldType::Bytes,
        other => bail!("Invalid scalar field type \"{}\"", other),
    })
}

fn flatten_group(
    group: &RawAstGroup,
    implicit_meta: bool,
) -> Result<Vec<(String, CompiledFieldType)>> {
    let mut out = Vec::new();
    if implicit_meta {
        for (k, node) in &group.meta {
            if let RawAstNode::Scalar(s) = node {
                out.push((k.clone(), parse_scalar_type(s)?));
            }
        }
    }
    for (k, node) in &group.items {
        match node {
            RawAstNode::Scalar(s) => {
                out.push((k.clone(), parse_scalar_type(s)?));
            }
            RawAstNode::Group(sub) => {
                let sub_fields = flatten_group(sub, implicit_meta)?;
                if sub.group_type == "object" {
                    out.push((k.clone(), CompiledFieldType::Object(sub_fields)));
                } else if sub.group_type == "array" {
                    let subtype = match &sub.subtype {
                        Some(st) => Some(Box::new(parse_scalar_type(st)?)),
                        None => None,
                    };
                    out.push((
                        k.clone(),
                        CompiledFieldType::Array {
                            subtype,
                            fields: sub_fields,
                            flags: sub.flags.clone(),
                        },
                    ));
                } else {
                    bail!("Invalid group type \"{}\"", sub.group_type);
                }
            }
        }
    }
    Ok(out)
}

/// Parses a `.def` definition string into a `CompiledDefinition`, matching `tera-data-parser/lib/parsers/def.js`.
fn flat_write_supported(fields:&[(String,CompiledFieldType)],has_refs:bool)->bool {
    if !has_refs {return fields.iter().all(|(_,ty)|!matches!(ty,CompiledFieldType::Object(_)));}
        // Verify all ref fields are flat POD-element arrays (at most 4 ref arrays).
        let mut ref_count = 0usize;
        for (_, ty) in fields {
            match ty {
                CompiledFieldType::RefArray => {
                    ref_count += 1;
                    if ref_count > 4 {
                        return false;
                    }
                }
                CompiledFieldType::Array {
                    subtype,
                    fields: sub_fields,
                    ..
                } => {
                    if let Some(st) = subtype {
                        if matches!(
                            **st,
                            CompiledFieldType::String
                                | CompiledFieldType::Bytes
                                | CompiledFieldType::Object(_)
                                | CompiledFieldType::Array { .. }
                                | CompiledFieldType::RefArray
                                | CompiledFieldType::RefBytes
                                | CompiledFieldType::RefString
                        ) {
                            return false;
                        }
                    } else {
                        let (sub_refs, sub_interleaved, _) = analyze_fields(sub_fields);
                        if sub_refs || sub_interleaved {
                            return false;
                        }
                    }
                }
                CompiledFieldType::RefBytes
                | CompiledFieldType::RefString
                | CompiledFieldType::String
                | CompiledFieldType::Bytes
                | CompiledFieldType::Object(_) => return false,
                _ => {}
            }
        }

    true
}

pub fn compile_def_str(content: &str, has_padding: bool) -> Result<CompiledDefinition> {
    let content = content.trim_start_matches('\u{feff}');
    let mut root = RawAstGroup {
        group_type: "root".to_string(),
        subtype: None,
        flags: Vec::new(),
        meta: Vec::new(),
        items: Vec::new(),
    };
    let mut implicit_meta = true;
    let mut group_path: Vec<usize> = Vec::new();

    for raw_line in content.lines() {
        let line = raw_line
            .split('#')
            .next()
            .unwrap_or("")
            .trim_matches(|c: char| c.is_whitespace() || c == '\u{feff}');
        if line.is_empty() {
            continue;
        }

        // Parse leading `-` markers for nesting depth
        let mut depth = 0usize;
        let mut rest = line;
        while let Some(stripped) = rest.strip_prefix('-') {
            depth += 1;
            rest = stripped.trim_start();
        }

        let Some((type_spec, key_raw)) = rest.rsplit_once(char::is_whitespace) else {
            continue;
        };
        let type_spec = type_spec.trim();
        let key = key_raw.trim().to_string();
        if type_spec.is_empty() || key.is_empty() {
            continue;
        }

        let mut base_type = type_spec;
        let mut subtype: Option<String> = None;
        let mut flags: Vec<String> = Vec::new();

        if let Some(bracket_start) = base_type.find('[') {
            if let Some(bracket_end) = base_type.rfind(']') {
                let inner = &base_type[bracket_start + 1..bracket_end];
                flags = inner
                    .split(',')
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
                    .collect();
                base_type = base_type[..bracket_start].trim();
            }
        }

        if let Some(angle_start) = base_type.find('<') {
            if let Some(angle_end) = base_type.rfind('>') {
                let inner = base_type[angle_start + 1..angle_end].trim().to_string();
                subtype = Some(inner);
                base_type = base_type[..angle_start].trim();
            }
        }

        if base_type == "count" {
            continue;
        }
        let effective_type = if base_type == "offset" {
            "ref"
        } else {
            base_type
        };

        if effective_type == "ref" {
            implicit_meta = false;
        }

        if depth > group_path.len() {
            // Move into the last item of current group
            let last_idx = {
                let cur = group_mut_at(&mut root, &group_path);
                cur.items.len().checked_sub(1).ok_or_else(|| {
                    anyhow!("Invalid nesting in .def at line: {}", raw_line)
                })?
            };
            group_path.push(last_idx);
        } else {
            while depth < group_path.len() {
                group_path.pop();
            }
        }

        if implicit_meta {
            let meta_type = match effective_type {
                "array" => Some("refArray"),
                "bytes" => Some("refBytes"),
                "string" => Some("refString"),
                _ => None,
            };
            if let Some(mt) = meta_type {
                let kp = compute_key_path(&root, &group_path, &key);
                push_meta_at_path(&mut root, &group_path, kp, mt);
            }
        }

        let cur = group_mut_at(&mut root, &group_path);
        if effective_type == "array" || effective_type == "object" {
            cur.items.push((
                key,
                RawAstNode::Group(RawAstGroup {
                    group_type: effective_type.to_string(),
                    subtype,
                    flags,
                    meta: Vec::new(),
                    items: Vec::new(),
                }),
            ));
        } else {
            cur.items
                .push((key, RawAstNode::Scalar(effective_type.to_string())));
        }
    }

    if !implicit_meta {
        link_meta_types_recursive(&mut root, &[])?;
    }

    let fields = flatten_group(&root, implicit_meta)?;
    let (has_refs, has_interleaved, fixed_wire_size) = analyze_fields(&fields);
    let flat_write_eligible = !has_interleaved && flat_write_supported(&fields, has_refs);
    let flat = if !has_interleaved {
        FlatLayout::compile_fields(&fields, has_padding).map(Arc::new)
    } else {
        None
    };
    let plan = build_codec_plan(&fields, has_refs, has_interleaved)?;
    Ok(CompiledDefinition::Standard {
        fields,
        has_padding,
        has_refs,
        has_interleaved,
        flat_write_eligible,
        fixed_wire_size,
        flat,
        plan,
    })
}

#[inline]
fn read_u8(buf: &[u8], pos: usize) -> Result<u8> {
    buf.get(pos)
        .copied()
        .ok_or_else(|| anyhow!("Buffer underflow reading u8 at {}", pos))
}

#[inline]
fn read_u16(buf: &[u8], pos: usize) -> Result<u16> {
    let slice = buf
        .get(pos..pos + 2)
        .ok_or_else(|| anyhow!("Buffer underflow reading u16 at {}", pos))?;
    Ok(u16::from_le_bytes([slice[0], slice[1]]))
}

#[inline]
fn read_i16(buf: &[u8], pos: usize) -> Result<i16> {
    let slice = buf
        .get(pos..pos + 2)
        .ok_or_else(|| anyhow!("Buffer underflow reading i16 at {}", pos))?;
    Ok(i16::from_le_bytes([slice[0], slice[1]]))
}

#[inline]
fn read_u32(buf: &[u8], pos: usize) -> Result<u32> {
    let slice = buf
        .get(pos..pos + 4)
        .ok_or_else(|| anyhow!("Buffer underflow reading u32 at {}", pos))?;
    Ok(u32::from_le_bytes([slice[0], slice[1], slice[2], slice[3]]))
}

#[inline]
fn read_i32(buf: &[u8], pos: usize) -> Result<i32> {
    let slice = buf
        .get(pos..pos + 4)
        .ok_or_else(|| anyhow!("Buffer underflow reading i32 at {}", pos))?;
    Ok(i32::from_le_bytes([slice[0], slice[1], slice[2], slice[3]]))
}

#[inline]
fn read_u64(buf: &[u8], pos: usize) -> Result<u64> {
    let slice = buf
        .get(pos..pos + 8)
        .ok_or_else(|| anyhow!("Buffer underflow reading u64 at {}", pos))?;
    Ok(u64::from_le_bytes(slice.try_into().unwrap()))
}

#[inline]
fn read_i64(buf: &[u8], pos: usize) -> Result<i64> {
    let slice = buf
        .get(pos..pos + 8)
        .ok_or_else(|| anyhow!("Buffer underflow reading i64 at {}", pos))?;
    Ok(i64::from_le_bytes(slice.try_into().unwrap()))
}

#[inline]
fn read_f32(buf: &[u8], pos: usize) -> Result<f32> {
    let slice = buf
        .get(pos..pos + 4)
        .ok_or_else(|| anyhow!("Buffer underflow reading f32 at {}", pos))?;
    Ok(f32::from_le_bytes([slice[0], slice[1], slice[2], slice[3]]))
}

#[inline]
fn read_f64(buf: &[u8], pos: usize) -> Result<f64> {
    let slice = buf
        .get(pos..pos + 8)
        .ok_or_else(|| anyhow!("Buffer underflow reading f64 at {}", pos))?;
    Ok(f64::from_le_bytes(slice.try_into().unwrap()))
}

fn read_utf16le_z(buf: &[u8], pos: usize) -> Result<(String, usize)> {
    let mut end = pos;
    let mut ascii = true;
    loop {
        let unit = read_u16(buf, end)?;
        if unit == 0 {
            break;
        }
        ascii &= unit & 0xff80 == 0;
        end += 2;
    }
    let units = buf[pos..end].chunks_exact(2);
    if ascii {
        let bytes = units.map(|unit| unit[0]).collect();
        return Ok((String::from_utf8(bytes).expect("ASCII was checked"), end));
    }
    let words: Vec<_> = units.map(|unit| u16::from_le_bytes([unit[0], unit[1]])).collect();
    Ok((String::from_utf16_lossy(&words), end))
}

fn decode_pod_fields(
    buf: &[u8],
    fields: &[(String, CompiledFieldType)],
    pos: &mut usize,
    target: &mut BTreeMap<String, FieldValue>,
) -> Result<()> {
    for (name, ty) in fields {
        match ty {
            CompiledFieldType::Object(sub_fields) => {
                let mut sub_map = match target.remove(name) {
                    Some(FieldValue::Object(existing)) => existing,
                    _ => BTreeMap::new(),
                };
                decode_pod_fields(buf, sub_fields, pos, &mut sub_map)?;
                target.insert(name.clone(), FieldValue::Object(sub_map));
            }
            pod => {
                let val = read_pod(buf, pos, pod)?;
                target.insert(name.clone(), val);
            }
        }
    }
    Ok(())
}

fn read_pod(buf: &[u8], pos: &mut usize, ty: &CompiledFieldType) -> Result<FieldValue> {
    let p = *pos;
    let val = match ty {
        CompiledFieldType::Bool => {
            *pos += 1;
            FieldValue::Bool(read_u8(buf, p)? != 0)
        }
        CompiledFieldType::Byte => {
            *pos += 1;
            FieldValue::Byte(read_u8(buf, p)?)
        }
        CompiledFieldType::Int16 => {
            *pos += 2;
            FieldValue::Int16(read_i16(buf, p)?)
        }
        CompiledFieldType::UInt16 => {
            *pos += 2;
            FieldValue::UInt16(read_u16(buf, p)?)
        }
        CompiledFieldType::Int32 => {
            *pos += 4;
            FieldValue::Int32(read_i32(buf, p)?)
        }
        CompiledFieldType::UInt32 => {
            *pos += 4;
            FieldValue::UInt32(read_u32(buf, p)?)
        }
        CompiledFieldType::Int64 => {
            *pos += 8;
            FieldValue::Int64(read_i64(buf, p)?)
        }
        CompiledFieldType::UInt64 => {
            *pos += 8;
            FieldValue::UInt64(read_u64(buf, p)?)
        }
        CompiledFieldType::Float => {
            *pos += 4;
            FieldValue::Float(read_f32(buf, p)?)
        }
        CompiledFieldType::Double => {
            *pos += 8;
            FieldValue::Double(read_f64(buf, p)?)
        }
        CompiledFieldType::Angle => {
            *pos += 2;
            let raw = read_i16(buf, p)? as f64;
            FieldValue::Angle(raw * MULT_INT16_TO_RAD)
        }
        CompiledFieldType::Vec3 => {
            let x = f64::from(read_f32(buf, p)?);
            let y = f64::from(read_f32(buf, p + 4)?);
            let z = f64::from(read_f32(buf, p + 8)?);
            *pos += 12;
            FieldValue::Vec3(Vec3 { x, y, z })
        }
        CompiledFieldType::Vec3fa => {
            let x = read_f32(buf, p)? as f64 * MULT_INT16_TO_RAD;
            let y = read_f32(buf, p + 4)? as f64 * MULT_INT16_TO_RAD;
            let z = read_f32(buf, p + 8)? as f64 * MULT_INT16_TO_RAD;
            *pos += 12;
            FieldValue::Vec3fa(Vec3 { x, y, z })
        }
        CompiledFieldType::SkillId32 => {
            *pos += 4;
            FieldValue::SkillId32(SkillId::from_u32(read_u32(buf, p)?))
        }
        CompiledFieldType::SkillId => {
            *pos += 8;
            FieldValue::SkillId(SkillId::from_u64(read_u64(buf, p)?))
        }
        CompiledFieldType::Customize => {
            *pos += 8;
            FieldValue::Customize(Customize::from_u64(read_u64(buf, p)?))
        }
        other => bail!("Not a POD field type: {:?}", other),
    };
    Ok(val)
}

#[inline]
fn join_real(prefix: &str, name: &str) -> String {
    if prefix.is_empty() {
        name.to_owned()
    } else {
        let mut s = String::with_capacity(prefix.len() + 1 + name.len());
        s.push_str(prefix);
        s.push('.');
        s.push_str(name);
        s
    }
}

fn decode_plan_steps(
    buf: &[u8],
    steps: &[CodecStep],
    pos: &mut usize,
    counts: &mut RefSlots<u32>,
    offsets: &mut RefSlots<u32>,
    target: &mut BTreeMap<String, FieldValue>,
) -> Result<()> {
    for step in steps {
        match step {
            CodecStep::RefArray { slot } => {
                let count = read_u16(buf, *pos)?;
                let offset = read_u16(buf, *pos + 2)?;
                *pos += 4;
                counts.set(*slot, u32::from(count));
                offsets.set(*slot, u32::from(offset));
            }
            CodecStep::RefBytes { slot } => {
                let offset = read_u16(buf, *pos)?;
                let count = read_u16(buf, *pos + 2)?;
                *pos += 4;
                offsets.set(*slot, u32::from(offset));
                counts.set(*slot, u32::from(count));
            }
            CodecStep::RefString { slot } => {
                let offset = read_u16(buf, *pos)?;
                *pos += 2;
                offsets.set(*slot, u32::from(offset));
            }
            CodecStep::String { name, slot } => {
                let raw_off = offsets.get(*slot);
                if raw_off == u32::MAX {
                    bail!("Missing refString offset for {}", name);
                }
                let (s, end_pos) = read_utf16le_z(buf, raw_off as usize)?;
                *pos = end_pos;
                target.insert(name.clone(), FieldValue::String(s));
            }
            CodecStep::Bytes { name, slot } => {
                let raw_off = offsets.get(*slot);
                if raw_off == u32::MAX {
                    bail!("Missing refBytes offset for {}", name);
                }
                let raw_count = counts.get(*slot);
                if raw_count == u32::MAX {
                    bail!("Missing refBytes count for {}", name);
                }
                let off = raw_off as usize;
                let count = raw_count as usize;
                let slice = buf.get(off..off + count).ok_or_else(|| {
                    anyhow!(
                        "Buffer underflow reading bytes {} at {}..{}",
                        name,
                        off,
                        off + count
                    )
                })?;
                *pos = off;
                target.insert(name.clone(), FieldValue::Bytes(slice.to_vec()));
            }
            CodecStep::Object { name, steps: sub } => {
                let mut sub_map = match target.remove(name) {
                    Some(FieldValue::Object(existing)) => existing,
                    _ => BTreeMap::new(),
                };
                decode_plan_steps(buf, sub, pos, counts, offsets, &mut sub_map)?;
                target.insert(name.clone(), FieldValue::Object(sub_map));
            }
            CodecStep::Array {
                name,
                slot,
                subtype,
                steps: sub,
            } => {
                let raw_count = counts.get(*slot);
                if raw_count == u32::MAX {
                    bail!("Missing refArray count for {}", name);
                }
                let raw_off = offsets.get(*slot);
                if raw_off == u32::MAX {
                    bail!("Missing refArray offset for {}", name);
                }
                let count = raw_count as usize;
                let mut cur_offset = raw_off as usize;
                let mut arr = Vec::with_capacity(count);
                for _ in 0..count {
                    let next_offset = read_u16(buf, cur_offset + 2)? as usize;
                    *pos = cur_offset + 4;
                    if let Some(st) = subtype {
                        if **st == CompiledFieldType::String {
                            let (s, end_pos) = read_utf16le_z(buf, cur_offset + 6)?;
                            *pos = end_pos;
                            arr.push(FieldValue::String(s));
                        } else {
                            arr.push(read_pod(buf, pos, st)?);
                        }
                    } else {
                        let mut elem_map = BTreeMap::new();
                        decode_plan_steps(buf, sub, pos, counts, offsets, &mut elem_map)?;
                        arr.push(FieldValue::Object(elem_map));
                    }
                    cur_offset = next_offset;
                }
                target.insert(name.clone(), FieldValue::Array(arr));
            }
            CodecStep::Pod { name, ty } => {
                let val = read_pod(buf, pos, ty)?;
                target.insert(name.clone(), val);
            }
        }
    }
    Ok(())
}

fn ensure_len(buf: &mut Vec<u8>, len: usize) {
    if buf.len() < len {
        buf.resize(len, 0);
    }
}

fn write_u8(buf: &mut Vec<u8>, pos: usize, val: u8) {
    ensure_len(buf, pos + 1);
    buf[pos] = val;
}

fn write_u16(buf: &mut Vec<u8>, pos: usize, val: u16) {
    ensure_len(buf, pos + 2);
    buf[pos..pos + 2].copy_from_slice(&val.to_le_bytes());
}

fn write_i16(buf: &mut Vec<u8>, pos: usize, val: i16) {
    ensure_len(buf, pos + 2);
    buf[pos..pos + 2].copy_from_slice(&val.to_le_bytes());
}

fn write_u32(buf: &mut Vec<u8>, pos: usize, val: u32) {
    ensure_len(buf, pos + 4);
    buf[pos..pos + 4].copy_from_slice(&val.to_le_bytes());
}

fn write_i32(buf: &mut Vec<u8>, pos: usize, val: i32) {
    ensure_len(buf, pos + 4);
    buf[pos..pos + 4].copy_from_slice(&val.to_le_bytes());
}

fn write_u64(buf: &mut Vec<u8>, pos: usize, val: u64) {
    ensure_len(buf, pos + 8);
    buf[pos..pos + 8].copy_from_slice(&val.to_le_bytes());
}

fn write_i64(buf: &mut Vec<u8>, pos: usize, val: i64) {
    ensure_len(buf, pos + 8);
    buf[pos..pos + 8].copy_from_slice(&val.to_le_bytes());
}

fn write_f32(buf: &mut Vec<u8>, pos: usize, val: f32) {
    ensure_len(buf, pos + 4);
    buf[pos..pos + 4].copy_from_slice(&val.to_le_bytes());
}

fn write_f64(buf: &mut Vec<u8>, pos: usize, val: f64) {
    ensure_len(buf, pos + 8);
    buf[pos..pos + 8].copy_from_slice(&val.to_le_bytes());
}

#[inline]
fn lookup_field_path<'a>(
    data: &'a BTreeMap<String, FieldValue>,
    path: &[String],
) -> Option<&'a FieldValue> {
    let first = path.first()?;
    let mut cur = data.get(first)?;
    for p in &path[1..] {
        cur = cur.as_object()?.get(p)?;
    }
    Some(cur)
}

fn write_pod(
    buf: &mut Vec<u8>,
    pos: &mut usize,
    ty: &CompiledFieldType,
    val: Option<&FieldValue>,
) -> Result<()> {
    let p = *pos;
    match ty {
        CompiledFieldType::Bool => {
            let v = match val {
                Some(FieldValue::Bool(b)) => u8::from(*b),
                Some(FieldValue::Byte(b)) => u8::from(*b != 0),
                _ => 0,
            };
            write_u8(buf, p, v);
            *pos += 1;
        }
        CompiledFieldType::Byte => {
            let v = match val {
                Some(FieldValue::Byte(b)) => *b,
                _ => 0,
            };
            write_u8(buf, p, v);
            *pos += 1;
        }
        CompiledFieldType::Int16 => {
            let v = match val {
                Some(FieldValue::Int16(n)) => *n,
                _ => 0,
            };
            write_i16(buf, p, v);
            *pos += 2;
        }
        CompiledFieldType::UInt16 => {
            let v = match val {
                Some(FieldValue::UInt16(n)) => *n,
                _ => 0,
            };
            write_u16(buf, p, v);
            *pos += 2;
        }
        CompiledFieldType::Int32 => {
            let v = match val {
                Some(FieldValue::Int32(n)) => *n,
                _ => 0,
            };
            write_i32(buf, p, v);
            *pos += 4;
        }
        CompiledFieldType::UInt32 => {
            let v = match val {
                Some(FieldValue::UInt32(n)) => *n,
                _ => 0,
            };
            write_u32(buf, p, v);
            *pos += 4;
        }
        CompiledFieldType::Int64 => {
            let v = match val {
                Some(FieldValue::Int64(n)) => *n,
                Some(FieldValue::UInt64(n)) => *n as i64,
                _ => 0,
            };
            write_i64(buf, p, v);
            *pos += 8;
        }
        CompiledFieldType::UInt64 => {
            let v = match val {
                Some(FieldValue::UInt64(n)) => *n,
                Some(FieldValue::Int64(n)) => *n as u64,
                _ => 0,
            };
            write_u64(buf, p, v);
            *pos += 8;
        }
        CompiledFieldType::Float => {
            let v = match val {
                Some(FieldValue::Float(f)) => *f,
                _ => 0.0,
            };
            write_f32(buf, p, v);
            *pos += 4;
        }
        CompiledFieldType::Double => {
            let v = match val {
                Some(FieldValue::Double(f)) => *f,
                _ => 0.0,
            };
            write_f64(buf, p, v);
            *pos += 8;
        }
        CompiledFieldType::Angle => {
            let v = match val {
                Some(FieldValue::Angle(rad)) => angle_to_wire(*rad),
                Some(FieldValue::Float(rad)) => angle_to_wire(f64::from(*rad)),
                _ => 0,
            };
            write_i16(buf, p, v);
            *pos += 2;
        }
        CompiledFieldType::Vec3 => {
            if let Some(FieldValue::Vec3(v) | FieldValue::Vec3fa(v)) = val {
                write_f32(buf, p, v.x as f32);
                write_f32(buf, p + 4, v.y as f32);
                write_f32(buf, p + 8, v.z as f32);
            } else {
                write_u64(buf, p, 0);
                write_u32(buf, p + 8, 0);
            }
            *pos += 12;
        }
        CompiledFieldType::Vec3fa => {
            if let Some(FieldValue::Vec3fa(v) | FieldValue::Vec3(v)) = val {
                write_f32(buf, p, (v.x as f64 * MULT_RAD_TO_INT16) as f32);
                write_f32(buf, p + 4, (v.y as f64 * MULT_RAD_TO_INT16) as f32);
                write_f32(buf, p + 8, (v.z as f64 * MULT_RAD_TO_INT16) as f32);
            } else {
                write_u64(buf, p, 0);
                write_u32(buf, p + 8, 0);
            }
            *pos += 12;
        }
        CompiledFieldType::SkillId32 => {
            let raw = match val {
                Some(FieldValue::SkillId32(s) | FieldValue::SkillId(s)) => s.to_u32(),
                Some(FieldValue::UInt32(id)) => {
                    SkillId {
                        npc: false,
                        kind: 1,
                        hunting_zone_id: 0,
                        id: *id,
                        has_unk: false,
                        reserved: 0,
                    }
                    .to_u32()
                }
                _ => 0,
            };
            write_u32(buf, p, raw);
            *pos += 4;
        }
        CompiledFieldType::SkillId => {
            let raw = match val {
                Some(FieldValue::SkillId(s) | FieldValue::SkillId32(s)) => s.to_u64(),
                Some(FieldValue::UInt32(id)) => {
                    SkillId {
                        npc: false,
                        kind: 1,
                        hunting_zone_id: 0,
                        id: *id,
                        has_unk: false,
                        reserved: 0,
                    }
                    .to_u64()
                }
                _ => 0,
            };
            write_u64(buf, p, raw);
            *pos += 8;
        }
        CompiledFieldType::Customize => {
            let raw = match val {
                Some(FieldValue::Customize(c)) => c.to_u64(),
                Some(FieldValue::UInt64(n)) => *n,
                _ => 0,
            };
            write_u64(buf, p, raw);
            *pos += 8;
        }
        other => bail!("Not a POD field type: {:?}", other),
    }
    Ok(())
}

fn write_utf16le_z(buf: &mut Vec<u8>, pos: &mut usize, s: &str) {
    if s.is_ascii() {
        let end = *pos + s.len() * 2;
        ensure_len(buf, end + 2);
        for (unit, byte) in buf[*pos..end].chunks_exact_mut(2).zip(s.bytes()) {
            unit.copy_from_slice(&[byte, 0]);
        }
        buf[end..end + 2].fill(0);
        *pos = end + 2;
        return;
    }
    buf.reserve(s.len().saturating_mul(2) + 2);
    if *pos == buf.len() {
        for unit in s.encode_utf16() {
            buf.extend_from_slice(&unit.to_le_bytes());
        }
        buf.extend_from_slice(&[0, 0]);
        *pos = buf.len();
        return;
    }
    for unit in s.encode_utf16() {
        write_u16(buf, *pos, unit);
        *pos += 2;
    }
    write_u16(buf, *pos, 0);
    *pos += 2;
}

fn encode_pod_fields(
    buf: &mut Vec<u8>,
    fields: &[(String, CompiledFieldType)],
    pos: &mut usize,
    data: Option<&BTreeMap<String, FieldValue>>,
) -> Result<()> {
    for (name, ty) in fields {
        match ty {
            CompiledFieldType::Object(sub_fields) => {
                let sub_data = data.and_then(|d| d.get(name)).and_then(|v| v.as_object());
                encode_pod_fields(buf, sub_fields, pos, sub_data)?;
            }
            pod => {
                let fval = data.and_then(|d| d.get(name));
                write_pod(buf, pos, pod, fval)?;
            }
        }
    }
    Ok(())
}

fn encode_plan_steps(
    buf: &mut Vec<u8>,
    steps: &[EncodeStep],
    invalid_interleaved: bool,
    pos: &mut usize,
    offset_slots: &mut RefSlots<usize>,
    data: Option<&BTreeMap<String, FieldValue>>,
) -> Result<()> {
    if invalid_interleaved {
        bail!("Interleaved arrays must be consecutive fields!");
    }

    for step in steps {
        match step {
            EncodeStep::InterleavedGroup { arrays } => {
                let Some(d) = data else {
                    continue;
                };
                let mut last_slots = [0usize; 8];
                let mut last_slots_heap = Vec::new();
                let use_inline = arrays.len() <= 8;
                let mut max_len = 0usize;
                for (i, arr_plan) in arrays.iter().enumerate() {
                    let slot = offset_slots.get(arr_plan.slot);
                    if slot == usize::MAX {
                        bail!("Missing refArray slot for {}", arr_plan.name);
                    }
                    if use_inline {
                        last_slots[i] = slot;
                    } else {
                        last_slots_heap.push(slot);
                    }
                    if let Some(FieldValue::Array(arr)) = d.get(&arr_plan.name) {
                        max_len = max_len.max(arr.len());
                    }
                }

                for elem_idx in 0..max_len {
                    for (i, arr_plan) in arrays.iter().enumerate() {
                        let Some(FieldValue::Array(arr)) = d.get(&arr_plan.name) else {
                            continue;
                        };
                        let Some(elem_val) = arr.get(elem_idx) else {
                            continue;
                        };
                        let last_slot = if use_inline {
                            last_slots[i]
                        } else {
                            last_slots_heap[i]
                        };
                        let here = *pos as u16;
                        write_u16(buf, last_slot, here);
                        write_u16(buf, *pos, here);
                        *pos += 2;
                        if use_inline {
                            last_slots[i] = *pos;
                        } else {
                            last_slots_heap[i] = *pos;
                        }
                        write_u16(buf, *pos, 0);
                        *pos += 2;

                        if let Some(st) = &arr_plan.subtype {
                            if **st == CompiledFieldType::String {
                                let str_off = (*pos + 2) as u16;
                                write_u16(buf, *pos, str_off);
                                *pos += 2;
                                let s = match elem_val {
                                    FieldValue::String(s) => s.as_str(),
                                    _ => "",
                                };
                                write_utf16le_z(buf, pos, s);
                            } else {
                                write_pod(buf, pos, st, Some(elem_val))?;
                            }
                        } else {
                            encode_plan_steps(
                                buf,
                                &arr_plan.steps,
                                arr_plan.invalid_interleaved,
                                pos,
                                offset_slots,
                                elem_val.as_object(),
                            )?;
                        }
                    }
                }
            }
            EncodeStep::RefArray { slot, path } => {
                let len = data
                    .and_then(|d| lookup_field_path(d, path))
                    .and_then(|v| match v {
                        FieldValue::Array(a) => Some(a.len() as u16),
                        _ => None,
                    })
                    .unwrap_or(0);
                write_u16(buf, *pos, len);
                *pos += 2;
                offset_slots.set(*slot, *pos);
                write_u16(buf, *pos, 0);
                *pos += 2;
            }
            EncodeStep::RefBytes { slot, path } => {
                let len = data
                    .and_then(|d| lookup_field_path(d, path))
                    .and_then(|v| match v {
                        FieldValue::Bytes(b) => Some(b.len() as u16),
                        _ => None,
                    })
                    .unwrap_or(0);
                offset_slots.set(*slot, *pos);
                write_u16(buf, *pos, 0);
                *pos += 2;
                write_u16(buf, *pos, len);
                *pos += 2;
            }
            EncodeStep::RefString { slot } => {
                offset_slots.set(*slot, *pos);
                write_u16(buf, *pos, 0);
                *pos += 2;
            }
            EncodeStep::String { name, slot } => {
                let off_slot = offset_slots.get(*slot);
                if off_slot == usize::MAX {
                    bail!("Missing refString slot for {}", name);
                }
                write_u16(buf, off_slot, *pos as u16);
                let s = data
                    .and_then(|d| d.get(name))
                    .and_then(|v| match v {
                        FieldValue::String(s) => Some(s.as_str()),
                        _ => None,
                    })
                    .unwrap_or("");
                write_utf16le_z(buf, pos, s);
            }
            EncodeStep::Bytes { name, slot } => {
                let off_slot = offset_slots.get(*slot);
                if off_slot == usize::MAX {
                    bail!("Missing refBytes slot for {}", name);
                }
                write_u16(buf, off_slot, *pos as u16);
                if let Some(FieldValue::Bytes(b)) = data.and_then(|d| d.get(name)) {
                    ensure_len(buf, *pos + b.len());
                    buf[*pos..*pos + b.len()].copy_from_slice(b);
                    *pos += b.len();
                }
            }
            EncodeStep::Object {
                name,
                steps: sub,
                invalid_interleaved: sub_invalid,
            } => {
                let sub_data = data.and_then(|d| d.get(name)).and_then(|v| v.as_object());
                encode_plan_steps(buf, sub, *sub_invalid, pos, offset_slots, sub_data)?;
            }
            EncodeStep::Array {
                name,
                slot,
                subtype,
                steps: sub,
                invalid_interleaved: sub_invalid,
            } => {
                let Some(FieldValue::Array(arr)) = data.and_then(|d| d.get(name)) else {
                    continue;
                };
                if arr.is_empty() {
                    continue;
                }
                let mut last_slot = offset_slots.get(*slot);
                if last_slot == usize::MAX {
                    bail!("Missing refArray slot for {}", name);
                }
                for elem_val in arr {
                    let here = *pos as u16;
                    write_u16(buf, last_slot, here);
                    write_u16(buf, *pos, here);
                    *pos += 2;
                    last_slot = *pos;
                    write_u16(buf, *pos, 0);
                    *pos += 2;

                    if let Some(st) = subtype {
                        if **st == CompiledFieldType::String {
                            let str_off = (*pos + 2) as u16;
                            write_u16(buf, *pos, str_off);
                            *pos += 2;
                            let s = match elem_val {
                                FieldValue::String(s) => s.as_str(),
                                _ => "",
                            };
                            write_utf16le_z(buf, pos, s);
                        } else {
                            write_pod(buf, pos, st, Some(elem_val))?;
                        }
                    } else {
                        encode_plan_steps(
                            buf,
                            sub,
                            *sub_invalid,
                            pos,
                            offset_slots,
                            elem_val.as_object(),
                        )?;
                    }
                }
            }
            EncodeStep::Pod { name, ty } => {
                let fval = data.and_then(|d| d.get(name));
                write_pod(buf, pos, ty, fval)?;
            }
        }
    }
    Ok(())
}

impl CompiledDefinition {
    pub fn has_padding(&self) -> bool {
        match self {
            CompiledDefinition::Standard { has_padding, .. }
            | CompiledDefinition::ChangeEquipPreset1 { has_padding } => *has_padding,
        }
    }

    pub fn parse(&self, buf: &[u8]) -> Result<BTreeMap<String, FieldValue>> {
        let mut pos = 4 + if self.has_padding() { 8 } else { 0 };
        match self {
            CompiledDefinition::Standard {
                fields,
                has_refs,
                plan,
                ..
            } => {
                let mut out = BTreeMap::new();
                if !has_refs {
                    decode_pod_fields(buf, fields, &mut pos, &mut out)?;
                } else {
                    let mut counts = RefSlots::new(plan.ref_slots, u32::MAX);
                    let mut offsets = RefSlots::new(plan.ref_slots, u32::MAX);
                    decode_plan_steps(
                        buf,
                        &plan.steps,
                        &mut pos,
                        &mut counts,
                        &mut offsets,
                        &mut out,
                    )?;
                }
                Ok(out)
            }
            CompiledDefinition::ChangeEquipPreset1 { .. } => {
                let count_items = read_u16(buf, pos)? as usize;
                let mut offset_items = read_u16(buf, pos + 2)? as usize;
                let count_crystals = read_u16(buf, pos + 4)? as usize;
                let mut offset_crystals = read_u16(buf, pos + 6)? as usize;
                let game_id = read_u64(buf, pos + 8)?;

                let mut items = Vec::with_capacity(count_items);
                let mut idx_items = 0usize;
                while offset_items != 0 && idx_items < count_items {
                    let next = read_u16(buf, offset_items + 2)? as usize;
                    let slot = read_u32(buf, offset_items + 4)?;
                    let dbid = read_u64(buf, offset_items + 8)?;
                    let passivity_set = read_u32(buf, offset_items + 16)?;
                    let mut m = BTreeMap::new();
                    m.insert("slot".to_string(), FieldValue::UInt32(slot));
                    m.insert("dbid".to_string(), FieldValue::UInt64(dbid));
                    m.insert(
                        "passivitySet".to_string(),
                        FieldValue::UInt32(passivity_set),
                    );
                    items.push(FieldValue::Object(m));
                    offset_items = next;
                    idx_items += 1;
                }

                let mut crystals = Vec::with_capacity(count_crystals);
                let mut idx_crystals = 0usize;
                while offset_crystals != 0 && idx_crystals < count_crystals {
                    let next = read_u16(buf, offset_crystals + 2)? as usize;
                    let slot = read_u32(buf, offset_crystals + 4)?;
                    let id = read_u32(buf, offset_crystals + 8)?;
                    let mut m = BTreeMap::new();
                    m.insert("slot".to_string(), FieldValue::UInt32(slot));
                    m.insert("id".to_string(), FieldValue::UInt32(id));
                    crystals.push(FieldValue::Object(m));
                    offset_crystals = next;
                    idx_crystals += 1;
                }

                let mut out = BTreeMap::new();
                out.insert("gameId".to_string(), FieldValue::UInt64(game_id));
                out.insert("items".to_string(), FieldValue::Array(items));
                out.insert("crystals".to_string(), FieldValue::Array(crystals));
                Ok(out)
            }
        }
    }

    pub fn write(&self, opcode: u16, data: &BTreeMap<String, FieldValue>) -> Result<Vec<u8>> {
        let header_len = 4 + if self.has_padding() { 8 } else { 0 };
        let initial_cap = match self {
            CompiledDefinition::Standard {
                fixed_wire_size,
                has_refs,
                ..
            } => header_len + *fixed_wire_size + if *has_refs { 64 } else { 0 },
            CompiledDefinition::ChangeEquipPreset1 { .. } => header_len + 64,
        };
        let mut buf = Vec::with_capacity(initial_cap);
        buf.resize(header_len, 0);
        let mut pos = header_len;

        match self {
            CompiledDefinition::Standard {
                fields,
                has_refs,
                has_interleaved,
                plan,
                ..
            } => {
                if !has_refs && !has_interleaved {
                    encode_pod_fields(&mut buf, fields, &mut pos, Some(data))?;
                } else {
                    let mut offset_slots = RefSlots::new(plan.ref_slots, usize::MAX);
                    encode_plan_steps(
                        &mut buf,
                        &plan.encode_steps,
                        plan.invalid_interleaved,
                        &mut pos,
                        &mut offset_slots,
                        Some(data),
                    )?;
                }
            }
            CompiledDefinition::ChangeEquipPreset1 { .. } => {
                let items = match data.get("items") {
                    Some(FieldValue::Array(a)) => a.as_slice(),
                    _ => &[],
                };
                let crystals = match data.get("crystals") {
                    Some(FieldValue::Array(a)) => a.as_slice(),
                    _ => &[],
                };
                let game_id = match data.get("gameId") {
                    Some(FieldValue::UInt64(n)) => *n,
                    Some(FieldValue::Int64(n)) => *n as u64,
                    _ => 0,
                };

                write_u16(&mut buf, pos, items.len() as u16);
                let mut last_item_slot = pos + 2;
                write_u16(&mut buf, pos + 2, 0);
                write_u16(&mut buf, pos + 4, crystals.len() as u16);
                let mut last_crystal_slot = pos + 6;
                write_u16(&mut buf, pos + 6, 0);
                write_u64(&mut buf, pos + 8, game_id);
                pos += 16;

                let mut num_written_crystals = 0usize;
                for item_val in items {
                    let Some(item) = item_val.as_object() else {
                        continue;
                    };
                    let here = pos as u16;
                    write_u16(&mut buf, last_item_slot, here);
                    write_u16(&mut buf, pos, here);
                    last_item_slot = pos + 2;
                    write_u16(&mut buf, pos + 2, 0);

                    let item_slot = match item.get("slot") {
                        Some(FieldValue::UInt32(n)) => *n,
                        _ => 0,
                    };
                    let dbid = match item.get("dbid") {
                        Some(FieldValue::UInt64(n)) => *n,
                        _ => 0,
                    };
                    let passivity_set = match item.get("passivitySet") {
                        Some(FieldValue::UInt32(n)) => *n,
                        _ => 0,
                    };
                    write_u32(&mut buf, pos + 4, item_slot);
                    write_u64(&mut buf, pos + 8, dbid);
                    write_u32(&mut buf, pos + 16, passivity_set);
                    pos += 20;

                    for crystal_val in crystals {
                        let Some(crystal) = crystal_val.as_object() else {
                            continue;
                        };
                        let c_slot = match crystal.get("slot") {
                            Some(FieldValue::UInt32(n)) => *n,
                            _ => 0,
                        };
                        if c_slot != item_slot {
                            continue;
                        }
                        let chere = pos as u16;
                        write_u16(&mut buf, last_crystal_slot, chere);
                        write_u16(&mut buf, pos, chere);
                        last_crystal_slot = pos + 2;
                        write_u16(&mut buf, pos + 2, 0);

                        let id = match crystal.get("id") {
                            Some(FieldValue::UInt32(n)) => *n,
                            Some(FieldValue::Int32(n)) => *n as u32,
                            _ => 0,
                        };
                        write_u32(&mut buf, pos + 4, c_slot);
                        write_u32(&mut buf, pos + 8, id);
                        pos += 12;
                        num_written_crystals += 1;
                    }
                }

                if num_written_crystals != crystals.len() {
                    bail!("Invalid data (crystals in slot without item)!");
                }
            }
        }

        buf.truncate(pos);
        let len = pos as u16;
        buf[0..2].copy_from_slice(&len.to_le_bytes());
        buf[2..4].copy_from_slice(&opcode.to_le_bytes());
        Ok(buf)
    }

    /// Direct binary fast-path encoder for flat `Standard` definitions (POD scalars
    /// plus optional flat POD-element `RefArray`/`Array` fields like `S_ACTION_STAGE`).
    /// Returns `Ok(None)` when the definition requires the general recursive encoder.
    pub fn write_flat_with<'a, F, A>(
        &self,
        opcode: u16,
        mut lookup_pod: F,
        mut lookup_array: A,
    ) -> Result<Option<Vec<u8>>>
    where
        F: FnMut(&str, &CompiledFieldType) -> Result<Option<FieldValue>>,
        A: FnMut(&str) -> Option<&'a [FieldValue]>,
    {
        let CompiledDefinition::Standard {
            fields,
            has_padding,
            has_refs,
            flat_write_eligible,
            fixed_wire_size,
            ..
        } = self
        else {
            return Ok(None);
        };
        if !*flat_write_eligible {
            return Ok(None);
        }

        let header_len = 4 + if *has_padding { 8 } else { 0 };
        if !*has_refs {
            let mut buf = vec![0u8; header_len + *fixed_wire_size];
            let mut pos = header_len;
            for (name, ty) in fields {
                let val = lookup_pod(name, ty)?;
                write_pod(&mut buf, &mut pos, ty, val.as_ref())?;
            }
            buf.truncate(pos);
            let len = pos as u16;
            buf[0..2].copy_from_slice(&len.to_le_bytes());
            buf[2..4].copy_from_slice(&opcode.to_le_bytes());
            return Ok(Some(buf));
        }

        let mut buf = Vec::with_capacity(header_len + *fixed_wire_size + 64);
        buf.resize(header_len + *fixed_wire_size, 0);
        let mut pos = header_len;
        let mut slots: [(&str, usize); 4] = [("", 0); 4];
        let mut slot_len = 0usize;

        for (name, ty) in fields {
            match ty {
                CompiledFieldType::RefArray => {
                    let len = lookup_array(name).map(|a| a.len() as u16).unwrap_or(0);
                    write_u16(&mut buf, pos, len);
                    pos += 2;
                    slots[slot_len] = (name.as_str(), pos);
                    slot_len += 1;
                    write_u16(&mut buf, pos, 0);
                    pos += 2;
                }
                CompiledFieldType::Array {
                    subtype,
                    fields: sub_fields,
                    ..
                } => {
                    let Some(arr) = lookup_array(name) else {
                        continue;
                    };
                    if arr.is_empty() {
                        continue;
                    }
                    let mut last_slot = slots[..slot_len]
                        .iter()
                        .find(|(k, _)| *k == name.as_str())
                        .map(|(_, s)| *s)
                        .ok_or_else(|| anyhow!("Missing refArray slot for {}", name))?;
                    for elem_val in arr {
                        let here = pos as u16;
                        write_u16(&mut buf, last_slot, here);
                        write_u16(&mut buf, pos, here);
                        pos += 2;
                        last_slot = pos;
                        write_u16(&mut buf, pos, 0);
                        pos += 2;
                        if let Some(st) = subtype {
                            write_pod(&mut buf, &mut pos, st, Some(elem_val))?;
                        } else {
                            encode_pod_fields(&mut buf, sub_fields, &mut pos, elem_val.as_object())?;
                        }
                    }
                }
                pod => {
                    let val = lookup_pod(name, pod)?;
                    write_pod(&mut buf, &mut pos, pod, val.as_ref())?;
                }
            }
        }

        buf.truncate(pos);
        let len = pos as u16;
        buf[0..2].copy_from_slice(&len.to_le_bytes());
        buf[2..4].copy_from_slice(&opcode.to_le_bytes());
        Ok(Some(buf))
    }

    /// Zero-allocation variant of `write_flat_with` for packets with flat POD-struct arrays
    /// (such as `S_ACTION_STAGE.animSeq`), streaming each element's subfields directly into
    /// the wire buffer without allocating `Vec<FieldValue>` or `BTreeMap`s.
    pub fn write_flat_with_rows<F, L, S>(
        &self,
        opcode: u16,
        mut lookup_pod: F,
        mut array_len: L,
        mut lookup_array_field: S,
    ) -> Result<Option<Vec<u8>>>
    where
        F: FnMut(&str, &CompiledFieldType) -> Result<Option<FieldValue>>,
        L: FnMut(&str) -> usize,
        S: FnMut(&str, usize, &str, &CompiledFieldType) -> Result<Option<FieldValue>>,
    {
        let CompiledDefinition::Standard {
            fields,
            has_padding,
            has_refs,
            flat_write_eligible,
            fixed_wire_size,
            ..
        } = self
        else {
            return Ok(None);
        };
        if !*flat_write_eligible {
            return Ok(None);
        }

        let header_len = 4 + if *has_padding { 8 } else { 0 };
        if !*has_refs {
            let mut buf = vec![0u8; header_len + *fixed_wire_size];
            let mut pos = header_len;
            for (name, ty) in fields {
                let val = lookup_pod(name, ty)?;
                write_pod(&mut buf, &mut pos, ty, val.as_ref())?;
            }
            buf.truncate(pos);
            let len = pos as u16;
            buf[0..2].copy_from_slice(&len.to_le_bytes());
            buf[2..4].copy_from_slice(&opcode.to_le_bytes());
            return Ok(Some(buf));
        }

        let mut buf = Vec::with_capacity(header_len + *fixed_wire_size + 64);
        buf.resize(header_len + *fixed_wire_size, 0);
        let mut pos = header_len;
        let mut slots: [(&str, usize); 4] = [("", 0); 4];
        let mut slot_len = 0usize;

        for (name, ty) in fields {
            match ty {
                CompiledFieldType::RefArray => {
                    let len = array_len(name) as u16;
                    write_u16(&mut buf, pos, len);
                    pos += 2;
                    slots[slot_len] = (name.as_str(), pos);
                    slot_len += 1;
                    write_u16(&mut buf, pos, 0);
                    pos += 2;
                }
                CompiledFieldType::Array {
                    subtype,
                    fields: sub_fields,
                    ..
                } => {
                    let len = array_len(name);
                    if len == 0 {
                        continue;
                    }
                    let mut last_slot = slots[..slot_len]
                        .iter()
                        .find(|(k, _)| *k == name.as_str())
                        .map(|(_, s)| *s)
                        .ok_or_else(|| anyhow!("Missing refArray slot for {}", name))?;
                    for idx in 0..len {
                        let here = pos as u16;
                        write_u16(&mut buf, last_slot, here);
                        write_u16(&mut buf, pos, here);
                        pos += 2;
                        last_slot = pos;
                        write_u16(&mut buf, pos, 0);
                        pos += 2;
                        if let Some(st) = subtype {
                            let val = lookup_array_field(name, idx, "", st)?;
                            write_pod(&mut buf, &mut pos, st, val.as_ref())?;
                        } else {
                            for (sub_name, sub_ty) in sub_fields {
                                let val = lookup_array_field(name, idx, sub_name, sub_ty)?;
                                write_pod(&mut buf, &mut pos, sub_ty, val.as_ref())?;
                            }
                        }
                    }
                }
                pod => {
                    let val = lookup_pod(name, pod)?;
                    write_pod(&mut buf, &mut pos, pod, val.as_ref())?;
                }
            }
        }

        buf.truncate(pos);
        let len = pos as u16;
        buf[0..2].copy_from_slice(&len.to_le_bytes());
        buf[2..4].copy_from_slice(&opcode.to_le_bytes());
        Ok(Some(buf))
    }

    pub fn clone_message(data: &BTreeMap<String, FieldValue>) -> BTreeMap<String, FieldValue> {
        data.clone()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ParsedSystemMessage {
    pub id: String,
    pub tokens: BTreeMap<String, String>,
}

/// Parses a TERA `@`-prefixed `\x0b`-delimited system message, matching `tera-data-parser/lib/protocol/index.js`.
pub fn parse_system_message(
    message: &str,
    code_to_name: &BTreeMap<u16, String>,
) -> Result<ParsedSystemMessage> {
    if !message.starts_with('@') {
        bail!("Invalid system message \"{}\" (expected @)", message);
    }
    let spl: Vec<&str> = message.split('\x0b').collect();
    let head = spl[0];
    let raw_num: u16 = head[1..]
        .split('?')
        .next()
        .unwrap_or("")
        .parse()
        .with_context(|| format!("Invalid system message header \"{}\"", head))?;

    let id = if let Some((_, suffix)) = head.split_once('?') {
        suffix.to_string()
    } else {
        code_to_name
            .get(&raw_num)
            .cloned()
            .ok_or_else(|| anyhow!("Non-mapped system message \"{}\" ({})", message, raw_num))?
    };

    let mut tokens = BTreeMap::new();
    let mut i = 2usize;
    while i < spl.len() {
        tokens.insert(spl[i - 1].to_string(), spl[i].to_string());
        i += 2;
    }

    Ok(ParsedSystemMessage { id, tokens })
}

/// Builds a TERA `@`-prefixed `\x0b`-delimited system message, matching `tera-data-parser/lib/protocol/index.js`.
pub fn build_system_message(
    id: &str,
    tokens: &BTreeMap<String, String>,
    name_to_code: &BTreeMap<String, u16>,
) -> Result<String> {
    let head = if id.starts_with('@') {
        id.to_string()
    } else {
        let code = name_to_code
            .get(id)
            .ok_or_else(|| anyhow!("Unknown system message \"{}\"", id))?;
        format!("@{}", code)
    };

    let mut parts = Vec::with_capacity(1 + tokens.len() * 2);
    parts.push(head);
    for (k, v) in tokens {
        parts.push(k.clone());
        parts.push(v.clone());
    }
    Ok(parts.join("\x0b"))
}

fn angle_to_wire(rad:f64)->i16{let value=rad*MULT_RAD_TO_INT16;if value.is_finite(){value.trunc().rem_euclid(65536.0)as u16 as i16}else{0}}

#[cfg(test)]
mod flat_reader_tests {
    use super::*;

    #[test]
    fn terminated_strings_match_utf16_semantics_at_unaligned_offsets() {
        for text in ["", "ABC! #", "A\u{00f1}\u{0700}\u{0800}\u{ac00}\u{1f601}"] {
            let mut buf = vec![0xff; 48];
            let mut pos = 3;
            write_utf16le_z(&mut buf, &mut pos, text);
            let wire: Vec<_> = text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
            assert_eq!(&buf[3..pos], wire);
            assert_eq!(buf[pos], 0xff);
            let mut appended = vec![0xff; 3];
            let mut cursor = appended.len();
            write_utf16le_z(&mut appended, &mut cursor, text);
            assert_eq!(cursor, pos);
            assert_eq!(appended, &buf[..pos]);
            assert_eq!(read_utf16le_z(&buf, 3).unwrap(), (text.to_owned(), pos - 2));
            assert!(read_utf16le_z(&buf[..pos - 1], 3).is_err());
        }
        let malformed = [0xdc00u16, 65, 0xd800, 0xd83d, 0xde01, 0xdfff];
        let buf: Vec<_> = malformed.into_iter().chain([0]).flat_map(u16::to_le_bytes).collect();
        assert_eq!(read_utf16le_z(&buf, 0).unwrap().0, String::from_utf16_lossy(&malformed));
    }

    fn assert_flat_matches_parse(def: &CompiledDefinition, bytes: &[u8], fields_to_check: &[&str]) {
        let layout = FlatLayout::compile(def).expect("expected FlatLayout");
        let parsed = def.parse(bytes).expect("compiled parse failed");
        let reader = layout.reader(bytes).expect("FlatReader unexpectedly fell back");
        for &name in fields_to_check {
            let expected = if let Some((parent, child)) = name.split_once('.') {
                parsed.get(parent).and_then(FieldValue::as_object).and_then(|m| m.get(child))
            } else {
                parsed.get(name)
            };
            assert_eq!(reader.get(name).as_ref(), expected, "field mismatch for {name}");
        }
    }

    #[test]
    fn flat_reader_matches_compiled_parse_for_pod_and_trailing_arrays() {
        // 1. Pure POD packet with signed two's-complement int64, Angle, Vec3, SkillId, SkillId32.
        let hp_def = compile_def_str(
            "int64 curHp\nint64 maxHp\nint64 diff\nuint32 type\nuint64 target\nuint64 source\nbool crit\nvec3 loc\nangle w\nskillid skill\nskillid32 shortSkill\n",
            false,
        )
        .unwrap();
        let mut hp_map = BTreeMap::new();
        hp_map.insert("curHp".into(), FieldValue::Int64(-12345));
        hp_map.insert("maxHp".into(), FieldValue::Int64(9_000_000_000));
        hp_map.insert("diff".into(), FieldValue::Int64(i64::MIN / 2));
        hp_map.insert("type".into(), FieldValue::UInt32(10));
        hp_map.insert("target".into(), FieldValue::UInt64(0x1122_3344_5566_7788));
        hp_map.insert("source".into(), FieldValue::UInt64(42));
        hp_map.insert("crit".into(), FieldValue::Bool(true));
        hp_map.insert("loc".into(), FieldValue::Vec3(Vec3 { x: 1.5, y: -2.25, z: 300.0 }));
        hp_map.insert("w".into(), FieldValue::Angle(1.25));
        hp_map.insert("skill".into(), FieldValue::SkillId(SkillId::from_u64(0x0400_0000_0001_86A0)));
        hp_map.insert("shortSkill".into(), FieldValue::SkillId32(SkillId::from_u32(0x0401_86A0)));
        let hp_bytes = hp_def.write(100, &hp_map).unwrap();
        assert_flat_matches_parse(
            &hp_def,
            &hp_bytes,
            &["curHp", "maxHp", "diff", "type", "target", "source", "crit", "loc", "w", "skill", "shortSkill"],
        );
        // Truncated packet must return None (forcing fallback to compiled.parse error).
        let layout = FlatLayout::compile(&hp_def).unwrap();
        assert!(layout.reader(&hp_bytes[..hp_bytes.len() - 1]).is_none());
        assert!(hp_def.parse(&hp_bytes[..hp_bytes.len() - 1]).is_err());

        // 2. S_EACH_SKILL_RESULT-style split object + trailing POD array (empty AND non-empty).
        let hit_def = compile_def_str(
            "uint64 source\nuint64 owner\nuint64 target\nint32 templateId\nskillid skill\nint32 stage\nint32 targeting\nint32 area\nuint32 id\nint32 time\nint64 value\nuint16 type\nuint16 npc\nbool crit\nbool stackExplode\nbool superArmor\nuint32 superArmorId\nuint32 hitCylinderId\nobject reaction\n- bool enable\n- bool push\n- bool air\n- bool airChain\n- vec3 loc\n- angle w\n- skillid skill\n- int32 stage\n- uint32 id\n- array animSeq\n-- uint32 duration\n-- float xyRate\n-- float zRate\n-- float distance\n",
            false,
        )
        .unwrap();
        for seq_len in [0usize, 2usize] {
            let mut reaction = BTreeMap::new();
            reaction.insert("enable".into(), FieldValue::Bool(seq_len > 0));
            reaction.insert("push".into(), FieldValue::Bool(false));
            reaction.insert("air".into(), FieldValue::Bool(false));
            reaction.insert("airChain".into(), FieldValue::Bool(false));
            reaction.insert("loc".into(), FieldValue::Vec3(Vec3 { x: 10.0, y: 20.0, z: 30.0 }));
            reaction.insert("w".into(), FieldValue::Angle(-0.5));
            reaction.insert("skill".into(), FieldValue::SkillId(SkillId::from_u64(0x0400_0000_0001_0001)));
            reaction.insert("stage".into(), FieldValue::Int32(1));
            reaction.insert("id".into(), FieldValue::UInt32(99));
            let mut steps = Vec::new();
            for i in 0..seq_len {
                let mut step = BTreeMap::new();
                step.insert("duration".into(), FieldValue::UInt32(200 + i as u32 * 50));
                step.insert("xyRate".into(), FieldValue::Float(1.0));
                step.insert("zRate".into(), FieldValue::Float(1.0));
                step.insert("distance".into(), FieldValue::Float(75.0));
                steps.push(FieldValue::Object(step));
            }
            reaction.insert("animSeq".into(), FieldValue::Array(steps));

            let mut msg = BTreeMap::new();
            msg.insert("source".into(), FieldValue::UInt64(1001));
            msg.insert("owner".into(), FieldValue::UInt64(1002));
            msg.insert("target".into(), FieldValue::UInt64(2001));
            msg.insert("templateId".into(), FieldValue::Int32(10104));
            msg.insert("skill".into(), FieldValue::SkillId(SkillId::from_u64(0x0400_0000_0003_1124)));
            msg.insert("value".into(), FieldValue::Int64(5_000_000));
            msg.insert("type".into(), FieldValue::UInt16(1));
            msg.insert("crit".into(), FieldValue::Bool(true));
            msg.insert("reaction".into(), FieldValue::Object(reaction));

            let bytes = hit_def.write(200, &msg).unwrap();
            assert_flat_matches_parse(
                &hit_def,
                &bytes,
                &["source", "owner", "target", "skill", "value", "type", "crit", "reaction.enable", "reaction.loc", "reaction.w", "reaction.id"],
            );
            // Corrupting the trailing array length must fall back cleanly.
            if seq_len > 0 {
                let layout = FlatLayout::compile(&hit_def).unwrap();
                assert!(layout.reader(&bytes[..bytes.len() - 4]).is_none());
            }
        }
    }
}

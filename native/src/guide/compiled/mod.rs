//! Compact bytecode VM for statically compiled guide callbacks.
//! Replaces 17 generated Rust modules (~62 MB .text) with a ~1.06 MB read-only
//! binary image (`guide.bin`) and zero-copy `&'static str` pools.
use super::runtime::{Class, Context, Host, ObjectPart, V};
use anyhow::{bail, Result};
use std::sync::{Arc, LazyLock};

const GUIDE_BIN: &[u8] = include_bytes!("../../../assets/tera-guide/guide.bin");

const OP_STEP: u8 = 1;
const OP_ARG: u8 = 2;
const OP_REST_ARG: u8 = 3;
const OP_UNDEF: u8 = 4;
const OP_NULL: u8 = 5;
const OP_BOOL: u8 = 6;
const OP_NUM: u8 = 7;
const OP_BIG: u8 = 8;
const OP_TEXT: u8 = 9;
const OP_REGEX: u8 = 10;
const OP_FUNC: u8 = 11;
const OP_CONST: u8 = 12;
const OP_MOV: u8 = 13;
const OP_CHILD_ENV: u8 = 14;
const OP_DECLARE: u8 = 15;
const OP_ASSIGN: u8 = 16;
const OP_VAR: u8 = 17;
const OP_GET: u8 = 18;
const OP_GET_STR: u8 = 19;
const OP_SET: u8 = 20;
const OP_SET_STR: u8 = 21;
const OP_DELETE: u8 = 22;
const OP_DELETE_STR: u8 = 23;
const OP_UNARY: u8 = 24;
const OP_BINARY: u8 = 25;
const OP_VEC_NEW: u8 = 26;
const OP_VEC_PUSH: u8 = 27;
const OP_VEC_EXTEND: u8 = 28;
const OP_ARRAY: u8 = 29;
const OP_CALL: u8 = 30;
const OP_OBJECT: u8 = 31;
const OP_TEMPLATE: u8 = 32;
const OP_CLASS: u8 = 33;
const OP_JMP: u8 = 34;
const OP_JMP_IF_FALSE: u8 = 35;
const OP_JMP_IF_TRUE: u8 = 36;
const OP_JMP_IF_NOT_UNDEF: u8 = 37;
const OP_JMP_IF_NOT_NULLISH: u8 = 38;
const OP_JMP_IF_NOT_EQ: u8 = 39;
const OP_ITER_VALUES: u8 = 40;
const OP_ITER_KEYS: u8 = 41;
const OP_ITER_NEXT: u8 = 42;
const OP_IDX_SET: u8 = 43;
const OP_JMP_IF_IDX_NEQ: u8 = 44;
const OP_JMP_IF_IDX_GT: u8 = 45;
const OP_TRY_PUSH: u8 = 46;
const OP_TRY_POP: u8 = 47;
const OP_THROW: u8 = 48;
const OP_RETURN: u8 = 49;
const OP_RETURN_UNDEF: u8 = 50;
const OP_CLASS_EXT: u8 = 51;

struct FuncMeta {
    is_program: bool,
    num_vregs: u16,
    num_eregs: u16,
    num_vecs: u16,
    num_idxs: u16,
    code_start: usize,
    code_end: usize,
}

struct Program {
    strings: Box<[&'static str]>,
    constants: Box<[&'static str]>,
    modules: Box<[(&'static str, usize, &'static str)]>,
    funcs: Box<[FuncMeta]>,
    bytecode: &'static [u8],
}

#[inline]
fn read_u16(buf: &[u8], pos: &mut usize) -> u16 {
    let p = *pos;
    *pos = p + 2;
    u16::from_le_bytes([buf[p], buf[p + 1]])
}

#[inline]
fn read_u32(buf: &[u8], pos: &mut usize) -> u32 {
    let p = *pos;
    *pos = p + 4;
    u32::from_le_bytes([buf[p], buf[p + 1], buf[p + 2], buf[p + 3]])
}

#[inline]
fn read_f64(buf: &[u8], pos: &mut usize) -> f64 {
    let p = *pos;
    *pos = p + 8;
    f64::from_le_bytes([
        buf[p],
        buf[p + 1],
        buf[p + 2],
        buf[p + 3],
        buf[p + 4],
        buf[p + 5],
        buf[p + 6],
        buf[p + 7],
    ])
}

#[inline]
fn read_i128(buf: &[u8], pos: &mut usize) -> i128 {
    let p = *pos;
    *pos = p + 16;
    let mut bytes = [0u8; 16];
    bytes.copy_from_slice(&buf[p..p + 16]);
    i128::from_le_bytes(bytes)
}

static PROGRAM: LazyLock<Program> = LazyLock::new(|| {
    let b = GUIDE_BIN;
    assert!(b.len() >= 8 && &b[..8] == b"TGBC0001", "Invalid guide bytecode");
    let mut p = 8usize;

    let str_count = read_u32(b, &mut p) as usize;
    let mut strings = Vec::with_capacity(str_count);
    for _ in 0..str_count {
        let len = read_u32(b, &mut p) as usize;
        let s = std::str::from_utf8(&b[p..p + len]).expect("UTF-8 string pool");
        p += len;
        strings.push(s);
    }

    let const_count = read_u32(b, &mut p) as usize;
    let mut constants = Vec::with_capacity(const_count);
    for _ in 0..const_count {
        let sid = read_u32(b, &mut p) as usize;
        constants.push(strings[sid]);
    }

    let mod_count = read_u32(b, &mut p) as usize;
    let mut modules = Vec::with_capacity(mod_count);
    for _ in 0..mod_count {
        let nid = read_u32(b, &mut p) as usize;
        let entry = read_u32(b, &mut p) as usize;
        let tid = read_u32(b, &mut p) as usize;
        modules.push((strings[nid], entry, strings[tid]));
    }

    let fn_count = read_u32(b, &mut p) as usize;
    let mut funcs = Vec::with_capacity(fn_count);
    for _ in 0..fn_count {
        let is_program = b[p] != 0;
        p += 1;
        let num_vregs = read_u16(b, &mut p);
        let num_eregs = read_u16(b, &mut p);
        let num_vecs = read_u16(b, &mut p);
        let num_idxs = read_u16(b, &mut p);
        let code_off = read_u32(b, &mut p) as usize;
        let code_len = read_u32(b, &mut p) as usize;
        funcs.push(FuncMeta {
            is_program,
            num_vregs,
            num_eregs,
            num_vecs,
            num_idxs,
            code_start: code_off,
            code_end: code_off + code_len,
        });
    }

    let bc_len = read_u32(b, &mut p) as usize;
    let bytecode = &b[p..p + bc_len];

    Program {
        strings: strings.into_boxed_slice(),
        constants: constants.into_boxed_slice(),
        modules: modules.into_boxed_slice(),
        funcs: funcs.into_boxed_slice(),
        bytecode,
    }
});

pub(super) static MODULES: LazyLock<&'static [(&'static str, usize, &'static str)]> =
    LazyLock::new(|| &PROGRAM.modules);

pub(super) static CONSTANTS: LazyLock<&'static [&'static str]> =
    LazyLock::new(|| &PROGRAM.constants);

pub(super) fn invoke(
    ctx: &mut Context,
    host: &mut Host<'_>,
    id: usize,
    parent: usize,
    args: &[V],
) -> Result<V> {
    let prog = &*PROGRAM;
    let Some(meta) = prog.funcs.get(id) else {
        bail!("Unknown compiled guide callback");
    };
    let code = &prog.bytecode[meta.code_start..meta.code_end];
    let strings = &prog.strings;

    let mut vregs = vec![V::Undefined; meta.num_vregs as usize];
    let mut eregs = vec![0usize; meta.num_eregs as usize];
    eregs[0] = if meta.is_program {
        parent
    } else {
        ctx.child(parent)
    };
    let mut vecs: Vec<Vec<V>> = vec![Vec::new(); meta.num_vecs as usize];
    let mut idxs: Vec<usize> = vec![0usize; meta.num_idxs as usize];
    let mut try_stack: Vec<(usize, usize)> = Vec::new();
    let mut pc = 0usize;

    macro_rules! try_op {
        ($expr:expr) => {
            match $expr {
                Ok(val) => val,
                Err(err) => {
                    if let Some((catch_pc, err_reg)) = try_stack.pop() {
                        vregs[err_reg] = ctx.error_value(&err.to_string());
                        pc = catch_pc;
                        continue;
                    }
                    return Err(err);
                }
            }
        };
    }

    while pc < code.len() {
        let op = code[pc];
        pc += 1;
        match op {
            OP_STEP => {
                try_op!(ctx.step());
            }
            OP_ARG => {
                let dst = read_u16(code, &mut pc) as usize;
                let idx = read_u16(code, &mut pc) as usize;
                vregs[dst] = args.get(idx).cloned().unwrap_or(V::Undefined);
            }
            OP_REST_ARG => {
                let dst = read_u16(code, &mut pc) as usize;
                let idx = read_u16(code, &mut pc) as usize;
                let rest = args.iter().skip(idx).cloned().collect();
                vregs[dst] = ctx.array(rest);
            }
            OP_UNDEF => {
                let dst = read_u16(code, &mut pc) as usize;
                vregs[dst] = V::Undefined;
            }
            OP_NULL => {
                let dst = read_u16(code, &mut pc) as usize;
                vregs[dst] = V::Null;
            }
            OP_BOOL => {
                let dst = read_u16(code, &mut pc) as usize;
                let b = code[pc] != 0;
                pc += 1;
                vregs[dst] = V::Bool(b);
            }
            OP_NUM => {
                let dst = read_u16(code, &mut pc) as usize;
                let v = read_f64(code, &mut pc);
                vregs[dst] = V::Num(v);
            }
            OP_BIG => {
                let dst = read_u16(code, &mut pc) as usize;
                let v = read_i128(code, &mut pc);
                vregs[dst] = V::Big(v);
            }
            OP_TEXT => {
                let dst = read_u16(code, &mut pc) as usize;
                let sid = read_u32(code, &mut pc) as usize;
                vregs[dst] = V::text(strings[sid]);
            }
            OP_REGEX => {
                let dst = read_u16(code, &mut pc) as usize;
                let pid = read_u32(code, &mut pc) as usize;
                let fid = read_u32(code, &mut pc) as usize;
                vregs[dst] = V::Regex(Arc::from(strings[pid]), Arc::from(strings[fid]));
            }
            OP_FUNC => {
                let dst = read_u16(code, &mut pc) as usize;
                let fid = read_u16(code, &mut pc) as usize;
                let er = read_u16(code, &mut pc) as usize;
                vregs[dst] = V::Function(fid, eregs[er]);
            }
            OP_CONST => {
                let dst = read_u16(code, &mut pc) as usize;
                let cid = read_u32(code, &mut pc) as usize;
                vregs[dst] = try_op!(ctx.constant(cid));
            }
            OP_MOV => {
                let dst = read_u16(code, &mut pc) as usize;
                let src = read_u16(code, &mut pc) as usize;
                vregs[dst] = vregs[src].clone();
            }
            OP_CHILD_ENV => {
                let dst = read_u16(code, &mut pc) as usize;
                let par = read_u16(code, &mut pc) as usize;
                eregs[dst] = ctx.child(eregs[par]);
            }
            OP_DECLARE => {
                let er = read_u16(code, &mut pc) as usize;
                let sid = read_u32(code, &mut pc) as usize;
                let src = read_u16(code, &mut pc) as usize;
                ctx.declare(eregs[er], strings[sid], vregs[src].clone());
            }
            OP_ASSIGN => {
                let er = read_u16(code, &mut pc) as usize;
                let sid = read_u32(code, &mut pc) as usize;
                let src = read_u16(code, &mut pc) as usize;
                ctx.assign(eregs[er], strings[sid], vregs[src].clone());
            }
            OP_VAR => {
                let dst = read_u16(code, &mut pc) as usize;
                let er = read_u16(code, &mut pc) as usize;
                let sid = read_u32(code, &mut pc) as usize;
                vregs[dst] = ctx.variable(eregs[er], strings[sid]);
            }
            OP_GET => {
                let dst = read_u16(code, &mut pc) as usize;
                let obj = read_u16(code, &mut pc) as usize;
                let key = read_u16(code, &mut pc) as usize;
                vregs[dst] = try_op!(ctx.get(host, vregs[obj].clone(), vregs[key].clone()));
            }
            OP_GET_STR => {
                let dst = read_u16(code, &mut pc) as usize;
                let obj = read_u16(code, &mut pc) as usize;
                let sid = read_u32(code, &mut pc) as usize;
                vregs[dst] = try_op!(ctx.get(host, vregs[obj].clone(), V::text(strings[sid])));
            }
            OP_SET => {
                let obj = read_u16(code, &mut pc) as usize;
                let key = read_u16(code, &mut pc) as usize;
                let val = read_u16(code, &mut pc) as usize;
                try_op!(ctx.set_prop(host, vregs[obj].clone(), vregs[key].clone(), vregs[val].clone(), eregs[0]));
            }
            OP_SET_STR => {
                let obj = read_u16(code, &mut pc) as usize;
                let sid = read_u32(code, &mut pc) as usize;
                let val = read_u16(code, &mut pc) as usize;
                try_op!(ctx.set_prop(host, vregs[obj].clone(), V::text(strings[sid]), vregs[val].clone(), eregs[0]));
            }
            OP_DELETE => {
                let dst = read_u16(code, &mut pc) as usize;
                let obj = read_u16(code, &mut pc) as usize;
                let key = read_u16(code, &mut pc) as usize;
                vregs[dst] = try_op!(ctx.delete(vregs[obj].clone(), vregs[key].clone()));
            }
            OP_DELETE_STR => {
                let dst = read_u16(code, &mut pc) as usize;
                let obj = read_u16(code, &mut pc) as usize;
                let sid = read_u32(code, &mut pc) as usize;
                vregs[dst] = try_op!(ctx.delete(vregs[obj].clone(), V::text(strings[sid])));
            }
            OP_UNARY => {
                let dst = read_u16(code, &mut pc) as usize;
                let op_id = read_u32(code, &mut pc) as usize;
                let arg = read_u16(code, &mut pc) as usize;
                vregs[dst] = try_op!(ctx.unary(strings[op_id], vregs[arg].clone()));
            }
            OP_BINARY => {
                let dst = read_u16(code, &mut pc) as usize;
                let op_id = read_u32(code, &mut pc) as usize;
                let lhs = read_u16(code, &mut pc) as usize;
                let rhs = read_u16(code, &mut pc) as usize;
                vregs[dst] = try_op!(ctx.binary(strings[op_id], vregs[lhs].clone(), vregs[rhs].clone()));
            }
            OP_VEC_NEW => {
                let vr = read_u16(code, &mut pc) as usize;
                vecs[vr].clear();
            }
            OP_VEC_PUSH => {
                let vr = read_u16(code, &mut pc) as usize;
                let val = read_u16(code, &mut pc) as usize;
                vecs[vr].push(vregs[val].clone());
            }
            OP_VEC_EXTEND => {
                let vr = read_u16(code, &mut pc) as usize;
                let val = read_u16(code, &mut pc) as usize;
                let items = try_op!(ctx.values(vregs[val].clone()));
                vecs[vr].extend(items);
            }
            OP_ARRAY => {
                let dst = read_u16(code, &mut pc) as usize;
                let vr = read_u16(code, &mut pc) as usize;
                let items = std::mem::take(&mut vecs[vr]);
                vregs[dst] = ctx.array(items);
            }
            OP_CALL => {
                let dst = read_u16(code, &mut pc) as usize;
                let func = read_u16(code, &mut pc) as usize;
                let vr = read_u16(code, &mut pc) as usize;
                let er = read_u16(code, &mut pc) as usize;
                let call_args = std::mem::take(&mut vecs[vr]);
                vregs[dst] = try_op!(ctx.call(host, vregs[func].clone(), call_args, eregs[er]));
            }
            OP_OBJECT => {
                let dst = read_u16(code, &mut pc) as usize;
                let count = read_u16(code, &mut pc) as usize;
                let mut parts = Vec::with_capacity(count);
                for _ in 0..count {
                    let kind = code[pc];
                    pc += 1;
                    match kind {
                        0 => {
                            let sid = read_u32(code, &mut pc) as usize;
                            let val = read_u16(code, &mut pc) as usize;
                            parts.push(ObjectPart::Entry(V::text(strings[sid]), vregs[val].clone()));
                        }
                        1 => {
                            let key = read_u16(code, &mut pc) as usize;
                            let val = read_u16(code, &mut pc) as usize;
                            parts.push(ObjectPart::Entry(vregs[key].clone(), vregs[val].clone()));
                        }
                        2 => {
                            let val = read_u16(code, &mut pc) as usize;
                            parts.push(ObjectPart::Spread(vregs[val].clone()));
                        }
                        _ => bail!("Invalid guide object part tag {kind}"),
                    }
                }
                vregs[dst] = try_op!(ctx.object_parts(parts));
            }
            OP_TEMPLATE => {
                let dst = read_u16(code, &mut pc) as usize;
                let count = read_u16(code, &mut pc) as usize;
                let mut out = String::new();
                for _ in 0..count {
                    let kind = code[pc];
                    pc += 1;
                    if kind == 0 {
                        let sid = read_u32(code, &mut pc) as usize;
                        out.push_str(strings[sid]);
                    } else {
                        let r = read_u16(code, &mut pc) as usize;
                        out.push_str(&ctx.display(&vregs[r]));
                    }
                }
                vregs[dst] = V::text(out);
            }
            OP_CLASS => {
                let er = read_u16(code, &mut pc) as usize;
                let name_id = read_u32(code, &mut pc) as usize;
                let has_ctor = code[pc] != 0;
                pc += 1;
                let ctor_fn = read_u16(code, &mut pc) as usize;
                let count = read_u16(code, &mut pc) as usize;
                let mut methods = Vec::with_capacity(count);
                for _ in 0..count {
                    let mid = read_u32(code, &mut pc) as usize;
                    let fid = read_u16(code, &mut pc) as usize;
                    methods.push((strings[mid], fid));
                }
                let class = V::Class(Arc::new(Class {
                    constructor: has_ctor.then_some(ctor_fn),
                    parent: eregs[er],
                    super_class: None,
                    methods,
                    getters: vec![],
                    setters: vec![],
                }));
                ctx.declare(eregs[er], strings[name_id], class);
            }
            OP_CLASS_EXT => {
                let er = read_u16(code, &mut pc) as usize;
                let name_id = read_u32(code, &mut pc) as usize;
                let has_super = code[pc] != 0;
                pc += 1;
                let super_reg = read_u16(code, &mut pc) as usize;
                let has_ctor = code[pc] != 0;
                pc += 1;
                let ctor_fn = read_u16(code, &mut pc) as usize;
                let count = read_u16(code, &mut pc) as usize;
                let mut methods = Vec::with_capacity(count);
                for _ in 0..count {
                    let mid = read_u32(code, &mut pc) as usize;
                    let fid = read_u16(code, &mut pc) as usize;
                    methods.push((strings[mid], fid));
                }
                let getter_count = read_u16(code, &mut pc) as usize;
                let mut getters = Vec::with_capacity(getter_count);
                for _ in 0..getter_count {
                    let gid = read_u32(code, &mut pc) as usize;
                    let fid = read_u16(code, &mut pc) as usize;
                    getters.push((strings[gid], fid));
                }
                let setter_count = read_u16(code, &mut pc) as usize;
                let mut setters = Vec::with_capacity(setter_count);
                for _ in 0..setter_count {
                    let sid = read_u32(code, &mut pc) as usize;
                    let fid = read_u16(code, &mut pc) as usize;
                    setters.push((strings[sid], fid));
                }
                let class = V::Class(Arc::new(Class {
                    constructor: has_ctor.then_some(ctor_fn),
                    parent: eregs[er],
                    super_class: has_super.then(|| vregs[super_reg].clone()),
                    methods,
                    getters,
                    setters,
                }));
                ctx.declare(eregs[er], strings[name_id], class);
            }
            OP_JMP => {
                pc = read_u32(code, &mut pc) as usize;
            }
            OP_JMP_IF_FALSE => {
                let cond = read_u16(code, &mut pc) as usize;
                let target = read_u32(code, &mut pc) as usize;
                if !vregs[cond].truthy() {
                    pc = target;
                }
            }
            OP_JMP_IF_TRUE => {
                let cond = read_u16(code, &mut pc) as usize;
                let target = read_u32(code, &mut pc) as usize;
                if vregs[cond].truthy() {
                    pc = target;
                }
            }
            OP_JMP_IF_NOT_UNDEF => {
                let val = read_u16(code, &mut pc) as usize;
                let target = read_u32(code, &mut pc) as usize;
                if !vregs[val].undefined() {
                    pc = target;
                }
            }
            OP_JMP_IF_NOT_NULLISH => {
                let val = read_u16(code, &mut pc) as usize;
                let target = read_u32(code, &mut pc) as usize;
                if !vregs[val].nullish() {
                    pc = target;
                }
            }
            OP_JMP_IF_NOT_EQ => {
                let lhs = read_u16(code, &mut pc) as usize;
                let rhs = read_u16(code, &mut pc) as usize;
                let target = read_u32(code, &mut pc) as usize;
                if !ctx.equal(&vregs[lhs], &vregs[rhs], true) {
                    pc = target;
                }
            }
            OP_ITER_VALUES => {
                let vr = read_u16(code, &mut pc) as usize;
                let ir = read_u16(code, &mut pc) as usize;
                let src = read_u16(code, &mut pc) as usize;
                vecs[vr] = try_op!(ctx.values(vregs[src].clone()));
                idxs[ir] = 0;
            }
            OP_ITER_KEYS => {
                let vr = read_u16(code, &mut pc) as usize;
                let ir = read_u16(code, &mut pc) as usize;
                let src = read_u16(code, &mut pc) as usize;
                vecs[vr] = try_op!(ctx.keys_values(vregs[src].clone()));
                idxs[ir] = 0;
            }
            OP_ITER_NEXT => {
                let vr = read_u16(code, &mut pc) as usize;
                let ir = read_u16(code, &mut pc) as usize;
                let dst = read_u16(code, &mut pc) as usize;
                let target = read_u32(code, &mut pc) as usize;
                let cur = idxs[ir];
                if cur >= vecs[vr].len() {
                    pc = target;
                } else {
                    vregs[dst] = vecs[vr][cur].clone();
                    idxs[ir] = cur + 1;
                }
            }
            OP_IDX_SET => {
                let ir = read_u16(code, &mut pc) as usize;
                let val = read_u32(code, &mut pc);
                idxs[ir] = if val == u32::MAX {
                    usize::MAX
                } else {
                    val as usize
                };
            }
            OP_JMP_IF_IDX_NEQ => {
                let ir = read_u16(code, &mut pc) as usize;
                let val = read_u32(code, &mut pc);
                let target = read_u32(code, &mut pc) as usize;
                let cmp = if val == u32::MAX {
                    usize::MAX
                } else {
                    val as usize
                };
                if idxs[ir] != cmp {
                    pc = target;
                }
            }
            OP_JMP_IF_IDX_GT => {
                let ir = read_u16(code, &mut pc) as usize;
                let val = read_u32(code, &mut pc) as usize;
                let target = read_u32(code, &mut pc) as usize;
                if idxs[ir] > val {
                    pc = target;
                }
            }
            OP_TRY_PUSH => {
                let catch_pc = read_u32(code, &mut pc) as usize;
                let err_reg = read_u16(code, &mut pc) as usize;
                try_stack.push((catch_pc, err_reg));
            }
            OP_TRY_POP => {
                try_stack.pop();
            }
            OP_THROW => {
                let val = read_u16(code, &mut pc) as usize;
                let msg = ctx.display(&vregs[val]);
                try_op!(Err(anyhow::anyhow!("{msg}")));
            }
            OP_RETURN => {
                let val = read_u16(code, &mut pc) as usize;
                return Ok(vregs[val].clone());
            }
            OP_RETURN_UNDEF => {
                return Ok(V::Undefined);
            }
            _ => bail!("Unknown guide bytecode opcode {op}"),
        }
    }
    Ok(V::Undefined)
}

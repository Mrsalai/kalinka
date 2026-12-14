//! Wave-local regions of a console wave64 compute program run as two host waves of 32
//! (`Rule::WaveWide` and the other exchanging forms on a Wave32 host, `lower::Lower::exchange`).
//!
//! Such a program keeps the console's 64-lane answer for every cross-lane operation: the two
//! host waves exchange their halves through group memory, between two group barriers. Where
//! not every lane runs the operation's block the halves cannot meet there, and `widen` takes
//! the enclosing per-lane branches wave-wide, which predicates their whole region in software.
//! In a large loop body that costs NVIDIA's `ptxas` far more registers than the host has, and
//! it spills (skuza-oss/vodka #1850: `CS_GenerateShadowMasks*`, ~58x).
//!
//! Two ways keep a region per host wave instead:
//!
//! - The entries of `by_hash::LOCAL_WAVE_BODY`: a byte range per program, checked by hand on
//!   that program, in which every lane mask read, lane read and lane write is taken per host
//!   wave (`lower::Lower::in_local_wave_body`). [`range_is_safe`] still refuses a range in which
//!   a branch that may now go another way in each half has a group barrier in its region.
//! - [`infer`]: early-outs whose per-half answer is provably the console's. A lane count of a
//!   mask `M` (`s_bcnt1_i32_b64`) compared with zero that only decides whether to skip a region
//!   whose work runs under an EXEC inside `M`: where one host half has no lane of `M` and the
//!   other has some, the console runs the region with no lane of the first half in EXEC (it
//!   does nothing there), and that half skipping it does the same nothing. The region must
//!   hold no other cross-lane work (that would need both halves), no group barrier (the
//!   post-dominator region of the branch: a barrier there would wait for a half that skipped
//!   it), no scalar store, and hand nothing past its end but VGPRs and the EXEC it was
//!   entered with. Its mask's ballot is then taken per host wave (`lower::Lower::mask_dword`).
//!
//! `LARP_LOCAL_WAVE_BODY` ([`mode`]): unset or `1` both, `table` only the entries, `0` neither
//! (every program as before #1850). A host of 64-lane waves runs the console's waves as they
//! are and has no exchange, so none of this applies there.

use std::collections::{HashMap, HashSet};

use crate::gfx10::{Fields, Operand};
use crate::ir::{self, EXEC, Exit, Program, Reg, Value};
use crate::structure::Structured;

/// What `LARP_LOCAL_WAVE_BODY` switches on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// `0` / `off` / `false`: every program keeps its 64-lane exchanges.
    Off,
    /// `table`: only the checked `by_hash::LOCAL_WAVE_BODY` entries.
    Table,
    /// Unset, `1` / `on` / `true`: the entries and [`infer`].
    On,
}

impl Mode {
    /// Whether the `by_hash::LOCAL_WAVE_BODY` entries apply.
    pub fn table(self) -> bool {
        self != Mode::Off
    }

    /// Whether [`infer`] runs.
    pub fn infer(self) -> bool {
        self == Mode::On
    }

    /// The mode a value of `LARP_LOCAL_WAVE_BODY` asks for; anything else is the default.
    pub fn parse(value: Option<&str>) -> Mode {
        match value.map(str::trim) {
            Some(v) if v == "0" || v.eq_ignore_ascii_case("off") || v.eq_ignore_ascii_case("false") => Mode::Off,
            Some(v) if v.eq_ignore_ascii_case("table") => Mode::Table,
            _ => Mode::On,
        }
    }
}

#[cfg(test)]
thread_local! {
    /// For tests on this thread: [`mode`] whatever the environment says.
    pub(super) static TEST_MODE: std::cell::Cell<Option<Mode>> = const { std::cell::Cell::new(None) };
}

/// The `LARP_LOCAL_WAVE_BODY` mode of this process (read once).
pub fn mode() -> Mode {
    #[cfg(test)]
    if let Some(m) = TEST_MODE.get() {
        return m;
    }
    static ASKED: std::sync::OnceLock<Mode> = std::sync::OnceLock::new();
    *ASKED.get_or_init(|| Mode::parse(std::env::var("LARP_LOCAL_WAVE_BODY").ok().as_deref()))
}

/// What one lowering of an exchanging program keeps per host wave.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct Local {
    /// The program's `by_hash::LOCAL_WAVE_BODY` range, where [`range_is_safe`].
    pub range: Option<(usize, usize)>,
    /// Masks (low dwords) every read of which as data is an early-out [`infer`] proved.
    pub masks: HashSet<Value>,
}

impl Local {
    /// What applies to `p` with the lowering details of the program being emitted.
    pub fn of(p: &Program, st: &Structured) -> Local {
        let l = super::by_hash::current_lowering();
        let range = l.local_wave_body.filter(|&(from, to)| range_is_safe(p, from, to));
        // Only programs no rule by hash names: the rules' own forms ask the halves in ways
        // this does not look at.
        let masks = if l == super::by_hash::Lowering::default() && mode().infer() {
            infer(p, st)
        } else {
            HashSet::new()
        };
        Local { range, masks }
    }
}

/// Each block's immediate post-dominator: another block, `p.blocks.len()` for the end of the
/// program (past every `s_endpgm` and indirect exit), `None` where no path ends the program.
pub(crate) fn post_dominators(p: &Program) -> Vec<Option<usize>> {
    let n = p.blocks.len();
    let exit = n;
    let ends = |b: usize| matches!(p.blocks[b].exit, Exit::End | Exit::Indirect);
    // The reverse graph from the end: a node's successors there are its predecessors.
    let reverse = |x: usize| -> Vec<usize> {
        if x == exit {
            (0..n).filter(|&b| ends(b)).collect()
        } else {
            p.blocks[x].preds.clone()
        }
    };
    let mut number = vec![usize::MAX; n + 1];
    let mut post = Vec::with_capacity(n + 1);
    let mut seen = vec![false; n + 1];
    seen[exit] = true;
    let mut stack = vec![(exit, reverse(exit), 0usize)];
    while let Some(top) = stack.last_mut() {
        if let Some(&next) = top.1.get(top.2) {
            top.2 += 1;
            if !seen[next] {
                seen[next] = true;
                let r = reverse(next);
                stack.push((next, r, 0));
            }
        } else {
            number[top.0] = post.len();
            post.push(top.0);
            stack.pop();
        }
    }
    let mut ipdom = vec![usize::MAX; n + 1];
    ipdom[exit] = exit;
    let forward = |x: usize| -> Vec<usize> {
        if ends(x) { vec![exit] } else { p.blocks[x].exit.successors().to_vec() }
    };
    let mut changed = true;
    while changed {
        changed = false;
        for &x in post.iter().rev() {
            if x == exit {
                continue;
            }
            let mut new = usize::MAX;
            for s in forward(x) {
                if ipdom[s] == usize::MAX {
                    continue;
                }
                new = if new == usize::MAX {
                    s
                } else {
                    let (mut a, mut b) = (s, new);
                    while a != b {
                        while number[a] < number[b] {
                            a = ipdom[a];
                        }
                        while number[b] < number[a] {
                            b = ipdom[b];
                        }
                    }
                    a
                };
            }
            if new != usize::MAX && ipdom[x] != new {
                ipdom[x] = new;
                changed = true;
            }
        }
    }
    ipdom.truncate(n);
    ipdom.into_iter().map(|d| (d != usize::MAX).then_some(d)).collect()
}

/// The blocks whose running depends on how block `b`'s branch goes (its control-dependent
/// region): those reached from its successors before its immediate post-dominator.
pub(crate) fn control_region(p: &Program, ipdom: &[Option<usize>], b: usize) -> Vec<bool> {
    let stop = ipdom[b];
    let mut inside = vec![false; p.blocks.len()];
    let mut work: Vec<usize> = p.blocks[b].exit.successors().to_vec();
    while let Some(x) = work.pop() {
        if Some(x) == stop || inside[x] {
            continue;
        }
        inside[x] = true;
        work.extend(p.blocks[x].exit.successors());
    }
    inside
}

fn has_barrier(block: &ir::Block) -> bool {
    block.insts.iter().any(|i| i.name() == "s_barrier")
}

/// The blocks holding a group barrier (`s_barrier`) in the control-dependent region of one of
/// `branches`: barriers that a host half going the other way at that branch would never reach.
pub(crate) fn divergent_barriers(p: &Program, ipdom: &[Option<usize>], branches: impl IntoIterator<Item = usize>) -> Vec<usize> {
    let mut found = vec![false; p.blocks.len()];
    for b in branches {
        for (x, &inside) in control_region(p, ipdom, b).iter().enumerate() {
            if inside && has_barrier(&p.blocks[x]) {
                found[x] = true;
            }
        }
    }
    (0..p.blocks.len()).filter(|&x| found[x]).collect()
}

/// Whether the branches a `LOCAL_WAVE_BODY` range `[from, to)` may now take per host half
/// (those on SCC or VCC, whose conditions the range's lane mask reads feed) leave no group
/// barrier in their regions: zero divergent barriers.
pub(crate) fn range_is_safe(p: &Program, from: usize, to: usize) -> bool {
    let per_half = (0..p.blocks.len()).filter(|&b| {
        let block = &p.blocks[b];
        (from..to).contains(&block.offset)
            && matches!(block.exit, Exit::Branch { .. })
            && block.insts.last().is_some_and(|i| {
                matches!(i.name(), "s_cbranch_scc0" | "s_cbranch_scc1" | "s_cbranch_vccz" | "s_cbranch_vccnz")
            })
    });
    let per_half: Vec<usize> = per_half.collect();
    if per_half.is_empty() {
        return true;
    }
    divergent_barriers(p, &post_dominators(p), per_half).is_empty()
}

/// What a lane mask value is, in every lane of a host half that has no lane of the tested
/// mask: nothing (`Zero`) or the EXEC the test's block ends with (`Old`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Abs {
    Zero,
    Old,
    Top,
}

type Fact = Option<Abs>;

fn join(a: Fact, b: Fact) -> Fact {
    match (a, b) {
        (None, x) | (x, None) => x,
        (Some(x), Some(y)) if x == y => Some(x),
        _ => Some(Abs::Top),
    }
}

fn and(a: Fact, b: Fact) -> Fact {
    match (a, b) {
        (Some(Abs::Zero), _) | (_, Some(Abs::Zero)) => Some(Abs::Zero),
        (None, _) | (_, None) => None,
        (Some(Abs::Old), Some(Abs::Old)) => Some(Abs::Old),
        _ => Some(Abs::Top),
    }
}

/// `a & !b`.
fn and_not(a: Fact, b: Fact) -> Fact {
    match (a, b) {
        (Some(Abs::Zero), _) => Some(Abs::Zero),
        (None, _) | (_, None) => None,
        (Some(Abs::Old), Some(Abs::Zero)) => Some(Abs::Old),
        (Some(Abs::Old), Some(Abs::Old)) => Some(Abs::Zero),
        _ => Some(Abs::Top),
    }
}

fn or(a: Fact, b: Fact) -> Fact {
    match (a, b) {
        (None, _) | (_, None) => None,
        (Some(Abs::Zero), x) | (x, Some(Abs::Zero)) => x,
        (Some(Abs::Old), Some(Abs::Old)) => Some(Abs::Old),
        _ => Some(Abs::Top),
    }
}

fn xor(a: Fact, b: Fact) -> Fact {
    match (a, b) {
        (None, _) | (_, None) => None,
        (Some(Abs::Zero), x) | (x, Some(Abs::Zero)) => x,
        (Some(Abs::Old), Some(Abs::Old)) => Some(Abs::Zero),
        _ => Some(Abs::Top),
    }
}

/// Scalar operations that keep a lane mask a mask (each lane's bit from the same lane's bits).
const MASK_OPS: &[&str] = &[
    "s_and_b64", "s_andn2_b64", "s_or_b64", "s_orn2_b64", "s_xor_b64", "s_nand_b64", "s_nor_b64",
    "s_xnor_b64", "s_not_b64", "s_mov_b64", "s_cselect_b64", "s_cmov_b64",
    "s_and_saveexec_b64", "s_andn2_saveexec_b64", "s_or_saveexec_b64", "s_xor_saveexec_b64",
    "s_orn2_saveexec_b64", "s_nand_saveexec_b64", "s_nor_saveexec_b64", "s_xnor_saveexec_b64",
    "s_andn1_saveexec_b64", "s_orn1_saveexec_b64", "s_andn1_wrexec_b64", "s_andn2_wrexec_b64",
];

/// Vector operations that read a lane mask as each lane's own bit.
fn reads_mask_per_lane(name: &str) -> bool {
    name.starts_with("v_cndmask")
        || name.starts_with("v_div_fmas")
        || (name.contains("_co_ci_") && (name.starts_with("v_add") || name.starts_with("v_sub")))
}

/// Work a host half that skips the region could not leave undone, or that asks other lanes.
fn forbidden(name: &str) -> bool {
    const PREFIXES: &[&str] = &[
        "s_store", "s_buffer_store", "s_atomic", "s_buffer_atomic", "s_scratch_store", "s_sendmsg",
        "s_barrier", "s_setpc", "s_swappc", "s_rfe", "s_trap", "s_setreg", "s_dcache_wb", "s_endpgm",
        "s_wqm", "s_bcnt", "s_ff0", "s_ff1", "s_flbit", "s_bitcmp", "s_bitreplicate", "s_quadmask",
        "s_movrel", "s_movk", "v_readlane", "v_writelane", "v_readfirstlane", "v_mbcnt", "v_permlane",
        "v_movrel", "v_swaprel", "ds_", "gds", "exp",
    ];
    PREFIXES.iter().any(|p| name.starts_with(p))
}

/// The pair an operand names, by dword (`k` 0 or 1), as read by `inst`; constants as values.
fn operand_fact(inst: &ir::Inst, op: &Operand, k: u8, fact: &dyn Fn(Value) -> Fact) -> Fact {
    match *op {
        Operand::Scalar { code, .. } => match inst.read(Reg::S(code + k)) {
            Some(v) => fact(v),
            None => Some(Abs::Top),
        },
        // inline 0
        Operand::Const(128) => Some(Abs::Zero),
        _ => Some(Abs::Top),
    }
}

/// One early-out [`infer`] looked at: the mask whose lanes are counted and the region the
/// count decides.
struct Test {
    lo: Value,
    hi: Option<Value>,
    /// The block closing with the branch and the index of the count in it.
    block: usize,
    count: usize,
}

fn uses_of(p: &Program) -> HashMap<Value, Vec<(usize, Option<usize>)>> {
    // (block, Some(instruction) | None for a phi of the block)
    let mut uses: HashMap<Value, Vec<(usize, Option<usize>)>> = HashMap::new();
    for (b, block) in p.blocks.iter().enumerate() {
        for phi in &block.phis {
            for &a in &phi.args {
                uses.entry(a).or_default().push((b, None));
            }
        }
        for (i, inst) in block.insts.iter().enumerate() {
            for &(_, v) in &inst.reads {
                uses.entry(v).or_default().push((b, Some(i)));
            }
        }
    }
    uses
}

/// The value `reg` holds where each block ends (`None`: not known, as before it is written).
fn reg_out(p: &Program, reg: Reg) -> Vec<Option<Value>> {
    let input = p.inputs.iter().find(|i| i.0 == reg).map(|i| i.1);
    let order = ir::reverse_postorder(&p.blocks);
    let mut out = vec![None; p.blocks.len()];
    loop {
        let mut changed = false;
        for &b in &order {
            let block = &p.blocks[b];
            let mut v = block.phis.iter().find(|phi| phi.reg == reg).map(|phi| phi.value);
            if v.is_none() {
                v = if b == 0 { input } else { block.preds.iter().find_map(|&q| out[q]) };
            }
            for inst in &block.insts {
                if let Some(w) = inst.write(reg) {
                    v = Some(w);
                }
            }
            if out[b] != v {
                out[b] = v;
                changed = true;
            }
        }
        if !changed {
            return out;
        }
    }
}

/// The early-out at block `b`, if its branch closes on a lane count of a mask compared with
/// zero, its "no lane" side being the branch's immediate post-dominator (a skip).
fn test_at(p: &Program, st: &Structured, ipdom: &[Option<usize>], uses: &HashMap<Value, Vec<(usize, Option<usize>)>>, b: usize) -> Option<(Test, usize)> {
    let block = &p.blocks[b];
    let Exit::Branch { taken, not_taken } = block.exit else { return None };
    let branch = block.insts.last()?;
    let on_one = match branch.name() {
        "s_cbranch_scc1" => true,
        "s_cbranch_scc0" => false,
        _ => return None,
    };
    let scc = branch.read(Reg::Scc)?;
    let last = block.insts.len() - 1;
    if uses.get(&scc).is_none_or(|u| u.len() != 1) {
        return None;
    }
    let def = block.insts[..last].iter().rposition(|i| i.write(Reg::Scc) == Some(scc))?;
    let d = &block.insts[def];
    // (the count, whether SCC 1 says "some lane")
    let (count, some_on_one) = match d.name() {
        // SCC of the count itself: the count is not 0
        "s_bcnt1_i32_b64" => {
            let Fields::Sop { dst: Some(Operand::Scalar { code, .. }), .. } = &d.fields else { return None };
            let x = d.write(Reg::S(*code))?;
            if uses.contains_key(&x) {
                return None;
            }
            (def, true)
        }
        n @ ("s_cmp_eq_u32" | "s_cmp_lg_u32") => {
            let Fields::Sop { src, .. } = &d.fields else { return None };
            let code = match src.as_slice() {
                [Operand::Scalar { code, .. }, Operand::Const(128)] | [Operand::Const(128), Operand::Scalar { code, .. }] => *code,
                _ => return None,
            };
            let x = d.read(Reg::S(code))?;
            if uses.get(&x).is_none_or(|u| u.len() != 1) {
                return None;
            }
            let c = block.insts[..def].iter().rposition(|i| i.write(Reg::S(code)) == Some(x))?;
            if block.insts[c].name() != "s_bcnt1_i32_b64" {
                return None;
            }
            (c, n == "s_cmp_lg_u32")
        }
        _ => return None,
    };
    let c = &block.insts[count];
    let Fields::Sop { src, .. } = &c.fields else { return None };
    let [Operand::Scalar { code, .. }] = src.as_slice() else { return None };
    let lo = c.read(Reg::S(*code))?;
    let hi = c.read(Reg::S(*code + 1));
    // a mask the lowering knows, set only in lanes that ran its writer: its ballot there is
    // the mask
    if !st.masks.contains_key(&lo) || !st.active.contains(&lo) || hi.is_some_and(|h| st.highs.get(&h) != Some(&lo)) {
        return None;
    }
    let (some, none) = if on_one == some_on_one { (taken, not_taken) } else { (not_taken, taken) };
    if some == none || ipdom[b] != Some(none) {
        return None;
    }
    Some((Test { lo, hi, block: b, count }, some))
}

/// Whether the region of the early-out `t` (entered at `some`) does, in a host half with no
/// lane of its mask, nothing that half skipping it would not do: see the module's docs.
fn region_is_local(p: &Program, st: &Structured, ipdom: &[Option<usize>], uses: &HashMap<Value, Vec<(usize, Option<usize>)>>, exec_out: &[[Option<Value>; 2]], t: &Test, some: usize) -> bool {
    let inside = control_region(p, ipdom, t.block);
    if inside[t.block] || !inside[some] {
        return false;
    }
    let region: Vec<usize> = ir::reverse_postorder(&p.blocks).into_iter().filter(|&x| inside[x]).collect();
    // one way in, from the test
    for &x in &region {
        let block = &p.blocks[x];
        if matches!(block.exit, Exit::End | Exit::Indirect) || has_barrier(block) {
            return false;
        }
        if block.preds.iter().any(|&q| !inside[q] && q != t.block) {
            return false;
        }
    }
    // the values the region writes, and their registers
    let mut defined: HashMap<Value, Reg> = HashMap::new();
    for &x in &region {
        let block = &p.blocks[x];
        for phi in &block.phis {
            defined.insert(phi.value, phi.reg);
        }
        for inst in &block.insts {
            for &(r, v) in &inst.writes {
                defined.insert(v, r);
            }
        }
    }
    let exec_b = exec_out[t.block];
    let mut facts: HashMap<Value, Abs> = HashMap::new();
    let seed = |v: Value| -> Fact {
        if v == t.lo || Some(v) == t.hi {
            Some(Abs::Zero)
        } else if exec_b.contains(&Some(v)) {
            Some(Abs::Old)
        } else {
            Some(Abs::Top)
        }
    };
    let mut rounds = 0;
    loop {
        rounds += 1;
        if rounds > 64 {
            return false;
        }
        let mut changed = false;
        for &x in &region {
            let block = &p.blocks[x];
            let get = |facts: &HashMap<Value, Abs>, v: Value| -> Fact {
                match facts.get(&v) {
                    Some(&a) => Some(a),
                    None if defined.contains_key(&v) => None,
                    None => seed(v),
                }
            };
            let mut set = |facts: &mut HashMap<Value, Abs>, v: Value, f: Fact| {
                if let Some(a) = f {
                    let old = facts.get(&v).copied();
                    let new = join(old, Some(a)).expect("some");
                    if old != Some(new) {
                        facts.insert(v, new);
                        changed = true;
                    }
                }
            };
            for phi in &block.phis {
                let f = phi.args.iter().fold(None, |acc, &a| join(acc, get(&facts, a)));
                set(&mut facts, phi.value, f);
            }
            for inst in &block.insts {
                let name = inst.name();
                let exec = |facts: &HashMap<Value, Abs>, k: u8| -> Fact {
                    inst.read(Reg::S(EXEC + k)).map_or(Some(Abs::Top), |v| get(facts, v))
                };
                if name.starts_with("v_cmp") {
                    // a compare writes no bit for a lane outside EXEC
                    let f = and(exec(&facts, 0), exec(&facts, 1));
                    let f = match f {
                        Some(Abs::Zero) => Some(Abs::Zero),
                        None => None,
                        _ => Some(Abs::Top),
                    };
                    for &(r, v) in &inst.writes {
                        if matches!(r, Reg::S(_)) {
                            set(&mut facts, v, f);
                        }
                    }
                    continue;
                }
                let Fields::Sop { dst, src, .. } = &inst.fields else {
                    for &(_, v) in &inst.writes {
                        set(&mut facts, v, Some(Abs::Top));
                    }
                    continue;
                };
                let of = |facts: &HashMap<Value, Abs>, i: usize, k: u8| -> Fact {
                    src.get(i).map_or(Some(Abs::Top), |op| operand_fact(inst, op, k, &|v| get(facts, v)))
                };
                let mut out: Vec<(Reg, Fact)> = Vec::new();
                let dst_code = match dst {
                    Some(Operand::Scalar { code, .. }) => Some(*code),
                    _ => None,
                };
                for k in 0..2u8 {
                    let (a, b, e) = (of(&facts, 0, k), of(&facts, 1, k), exec(&facts, k));
                    let saved = |out: &mut Vec<(Reg, Fact)>, new_exec: Fact| {
                        if let Some(code) = dst_code {
                            out.push((Reg::S(code + k), e));
                        }
                        out.push((Reg::S(EXEC + k), new_exec));
                    };
                    let r = match name {
                        "s_and_saveexec_b64" => {
                            saved(&mut out, and(a, e));
                            continue;
                        }
                        "s_andn2_saveexec_b64" => {
                            saved(&mut out, and_not(a, e));
                            continue;
                        }
                        "s_or_saveexec_b64" => {
                            saved(&mut out, or(a, e));
                            continue;
                        }
                        "s_xor_saveexec_b64" => {
                            saved(&mut out, xor(a, e));
                            continue;
                        }
                        "s_and_b64" => and(a, b),
                        "s_andn2_b64" => and_not(a, b),
                        "s_or_b64" => or(a, b),
                        "s_xor_b64" => xor(a, b),
                        "s_mov_b64" => a,
                        "s_cselect_b64" => join(a, b),
                        _ => Some(Abs::Top),
                    };
                    if let Some(code) = dst_code {
                        out.push((Reg::S(code + k), r));
                    }
                }
                for &(r, v) in &inst.writes {
                    let f = out.iter().rev().find(|o| o.0 == r).map_or(Some(Abs::Top), |o| o.1);
                    let f = if r == Reg::Scc { Some(Abs::Top) } else { f };
                    set(&mut facts, v, f);
                }
            }
        }
        if !changed {
            break;
        }
    }
    let fact = |v: Value| -> Abs {
        match facts.get(&v) {
            Some(&a) => a,
            None if defined.contains_key(&v) => Abs::Top,
            None => seed(v).unwrap_or(Abs::Top),
        }
    };
    let is_mask = |v: Value| st.masks.contains_key(&v) || st.highs.contains_key(&v);
    for &x in &region {
        for inst in &p.blocks[x].insts {
            let name = inst.name();
            if forbidden(name) {
                return false;
            }
            let scalar = name.starts_with("s_");
            for &(r, v) in &inst.reads {
                match r {
                    Reg::S(c) if c == EXEC || c == EXEC + 1 => {
                        // vector work runs in no lane of a half without the mask
                        if !scalar && fact(v) != Abs::Zero {
                            return false;
                        }
                        if scalar && !MASK_OPS.contains(&name) && !name.starts_with("s_cbranch") {
                            return false;
                        }
                    }
                    Reg::S(_) if is_mask(v) => {
                        let ok = if scalar {
                            MASK_OPS.contains(&name) || name.starts_with("s_cbranch")
                        } else {
                            reads_mask_per_lane(name)
                        };
                        if !ok {
                            return false;
                        }
                    }
                    // SCC of a mask operation as data is "some lane of the wave": both halves
                    Reg::Scc if st.scc_some.contains_key(&v) && !name.starts_with("s_cbranch") => return false,
                    _ => {}
                }
            }
        }
    }
    // Nothing leaves but VGPRs (a lane outside EXEC keeps its own) and the EXEC the region was
    // entered with.
    for (&v, &r) in &defined {
        let outside = uses.get(&v).is_some_and(|u| u.iter().any(|&(b, _)| !inside[b]));
        if !outside {
            continue;
        }
        match r {
            Reg::V(_) => {}
            Reg::S(c) if (c == EXEC || c == EXEC + 1) && fact(v) == Abs::Old => {}
            _ => return false,
        }
    }
    true
}

/// The masks (low dwords) of a program whose every read as data is an early-out whose
/// answer per host half is the console's (see the module's docs): taken per host wave, they
/// need no exchange and no wave-wide branch around them.
pub(crate) fn infer(p: &Program, st: &Structured) -> HashSet<Value> {
    if !p.wave64 || p.blocks.is_empty() {
        return HashSet::new();
    }
    let ipdom = post_dominators(p);
    let uses = uses_of(p);
    let (lo_out, hi_out) = (reg_out(p, Reg::S(EXEC)), reg_out(p, Reg::S(EXEC + 1)));
    let exec_out: Vec<[Option<Value>; 2]> = lo_out.into_iter().zip(hi_out).map(|(a, b)| [a, b]).collect();
    // accepted count sites, by mask
    let mut sites: HashMap<Value, Vec<(usize, usize)>> = HashMap::new();
    let mut refused: HashSet<Value> = HashSet::new();
    for b in 0..p.blocks.len() {
        let Some((t, some)) = test_at(p, st, &ipdom, &uses, b) else { continue };
        if region_is_local(p, st, &ipdom, &uses, &exec_out, &t, some) {
            sites.entry(t.lo).or_default().push((t.block, t.count));
        } else {
            refused.insert(t.lo);
        }
    }
    // Every read of the mask as data must be one of them: the lowering takes a mask's ballot
    // once, for all its reads.
    sites.retain(|lo, at| {
        if refused.contains(lo) {
            return false;
        }
        let hi = st.highs.iter().find(|e| e.1 == lo).map(|e| *e.0);
        p.blocks.iter().enumerate().all(|(b, block)| {
            block.insts.iter().enumerate().all(|(i, inst)| {
                let reads = inst.reads.iter().any(|&(r, v)| {
                    !matches!(r, Reg::S(c) if c == EXEC || c == EXEC + 1) && (v == *lo || Some(v) == hi)
                });
                let name = inst.name();
                !reads
                    || at.contains(&(b, i))
                    || MASK_OPS.contains(&name)
                    || name.starts_with("s_cbranch")
                    || (!name.starts_with("s_") && reads_mask_per_lane(name))
            })
        })
    });
    sites.into_keys().collect()
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use crate::structure;

    const S_ENDPGM: u32 = 0xBF81_0000;
    const S_BARRIER: u32 = 0xBF8A_0000;
    const VCC_LO: u32 = 106;
    const EXEC_LO: u32 = 126;

    /// SOPP branch `op` (4 scc0, 5 scc1, 8 execz) over `skip` dwords.
    const fn branch(op: u32, skip: u32) -> u32 {
        0xBF80_0000 | op << 16 | skip
    }

    /// The early-out [`infer`] is for, behind a per-lane skip of lane 0 (so that its block is
    /// not run by every lane): `v_cmp_eq_u32 vcc, 0, v0`, `s_bcnt1_i32_b64 s22, vcc`,
    /// `s_cmp_eq_u32 s22, 0`, `s_cbranch_scc1` to the join, and in the region EXEC narrowed to
    /// VCC, `v0 = 7`, EXEC restored. `extra`: words put in the region after the narrowing.
    /// `narrow`: whether the region narrows EXEC at all.
    pub(in crate::emit) fn early_out(extra: &[u32], narrow: bool) -> Vec<u32> {
        let region_len = 1 + extra.len() as u32 + if narrow { 2 } else { 0 };
        let mut body = vec![
            // v_cmp_eq_u32 vcc, 0, v0
            0x7C00_0000 | 0xC2 << 17 | 128,
            // s_and_saveexec_b64 s[20:21], vcc
            0xBE80_0000 | 20 << 16 | 0x24 << 8 | VCC_LO,
            // s_cbranch_execz to the join
            branch(8, 4 + region_len),
            // v_cmp_eq_u32 vcc, 0, v0
            0x7C00_0000 | 0xC2 << 17 | 128,
            // s_bcnt1_i32_b64 s22, vcc
            0xBE80_0000 | 22 << 16 | 0x10 << 8 | VCC_LO,
            // s_cmp_eq_u32 s22, 0
            0xBF00_0000 | 0x06 << 16 | 128 << 8 | 22,
            // s_cbranch_scc1 to the join (no lane of VCC)
            branch(5, region_len),
        ];
        if narrow {
            // s_and_saveexec_b64 s[26:27], vcc
            body.push(0xBE80_0000 | 26 << 16 | 0x24 << 8 | VCC_LO);
        }
        body.extend_from_slice(extra);
        // v_mov_b32 v0, 7
        body.push(0x7E00_0000 | 0x001 << 9 | 135);
        if narrow {
            // s_or_b64 exec, exec, s[26:27]
            body.push(0x8000_0000 | 0x11 << 23 | EXEC_LO << 16 | 26 << 8 | EXEC_LO);
        }
        body.extend([
            // the join: s_or_b64 exec, exec, s[20:21]
            0x8000_0000 | 0x11 << 23 | EXEC_LO << 16 | 20 << 8 | EXEC_LO,
        ]);
        body
    }

    fn program(body: &[u32]) -> Program {
        let mut words = body.to_vec();
        words.push(S_ENDPGM);
        let code: Vec<u8> = words.iter().flat_map(|w| w.to_le_bytes()).collect();
        ir::build(&code, true, 8).expect("ir::build")
    }

    fn inferred(body: &[u32]) -> usize {
        let p = program(body);
        let st = structure::structure(&p).expect("structure");
        infer(&p, &st).len()
    }

    #[test]
    fn modes_parse_as_documented() {
        assert_eq!(Mode::parse(None), Mode::On);
        for on in ["1", "on", " ON ", "true", "anything"] {
            assert_eq!(Mode::parse(Some(on)), Mode::On, "{on}");
        }
        for off in ["0", "off", "Off", "false", " 0 "] {
            assert_eq!(Mode::parse(Some(off)), Mode::Off, "{off}");
        }
        assert_eq!(Mode::parse(Some("table")), Mode::Table);
        assert!(Mode::On.table() && Mode::On.infer());
        assert!(Mode::Table.table() && !Mode::Table.infer());
        assert!(!Mode::Off.table() && !Mode::Off.infer());
    }

    #[test]
    fn post_dominators_of_a_skip_are_its_join() {
        let p = program(&early_out(&[], true));
        let ipdom = post_dominators(&p);
        let at = |offset: usize| p.blocks.iter().position(|b| b.offset == offset).expect("block");
        // the outer skip (closing 0x00) and the early-out (closing 0x0c) both join at the
        // restore (0x28)
        let join = at(0x28);
        assert_eq!(ipdom[at(0x00)], Some(join));
        assert_eq!(ipdom[at(0x0c)], Some(join));
        assert_eq!(ipdom[at(0x1c)], Some(join));
        assert_eq!(ipdom[join], Some(p.blocks.len()));
        let region = control_region(&p, &ipdom, at(0x0c));
        assert_eq!(region.iter().filter(|&&r| r).count(), 1);
        assert!(region[at(0x1c)]);
    }

    #[test]
    fn the_narrowed_early_out_is_inferred() {
        assert_eq!(inferred(&early_out(&[], true)), 1);
    }

    #[test]
    fn a_barrier_in_the_region_is_a_divergent_barrier() {
        let body = early_out(&[S_BARRIER], true);
        assert_eq!(inferred(&body), 0);
        let p = program(&body);
        let ipdom = post_dominators(&p);
        let test = p.blocks.iter().position(|b| b.offset == 0x0c).expect("block");
        assert_eq!(divergent_barriers(&p, &ipdom, [test]).len(), 1);
        // a range holding the per-half test is refused; one holding none of its branches is not
        let join = 4 * (body.len() - 1);
        assert!(!range_is_safe(&p, 0x0c, join));
        assert!(range_is_safe(&p, 0x1c, join));
    }

    #[test]
    fn a_region_that_does_not_narrow_exec_is_refused() {
        // the region's vector write runs in the lanes of a half with no lane of VCC
        assert_eq!(inferred(&early_out(&[], false)), 0);
    }

    #[test]
    fn group_memory_and_lane_reads_in_the_region_are_refused() {
        // ds_write_b32 v1, v0 (group memory: a cross-half reduction could ride on it)
        assert_eq!(inferred(&early_out(&[0xD834_0000, 0x0000_0001], true)), 0);
        // v_readfirstlane_b32 s30, v0
        assert_eq!(inferred(&early_out(&[0x7E00_0000 | 30 << 17 | 0x02 << 9 | 256], true)), 0);
    }

    #[test]
    fn a_scalar_leaving_the_region_is_refused() {
        // s_mov_b32 s30, 5 in the region, read after the join
        let mut body = early_out(&[0xBE80_0000 | 30 << 16 | 0x03 << 8 | 133], true);
        // v_mov_b32 v1, s30
        body.push(0x7E00_0000 | 1 << 17 | 0x001 << 9 | 30);
        assert_eq!(inferred(&body), 0);
    }

    #[test]
    fn a_count_read_as_data_is_not_an_early_out() {
        let mut body = early_out(&[], true);
        // v_mov_b32 v1, s22 after the join: the count itself is data
        body.push(0x7E00_0000 | 1 << 17 | 0x001 << 9 | 22);
        assert_eq!(inferred(&body), 0);
    }
}

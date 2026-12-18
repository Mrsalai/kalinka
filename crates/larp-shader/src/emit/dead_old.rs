//! Lane-guarded vector writes whose old value no lane outside the guard ever reads.
//!
//! A VGPR write under a lane guard keeps, in the lanes outside the guard, the register's
//! old value: the lowering joins the new value with it (`select(guard, new, old)`). On the
//! console that costs nothing (the lanes keep what the register holds), but here the old
//! value must stay alive up to the join, and the console's compiler often reuses a
//! register for an unrelated variable: the old value is then dead in the console program,
//! yet the join keeps it alive across everything between its last use and the write.
//!
//! [`find`] follows, per candidate write, the lanes that keep the old value (outside the
//! guard, among those that run the write) through the values that carry it: later
//! writes of the register that keep it in their own outside lanes, and joins. Where an
//! instruction reads such a value as an operand, in a lane that may be one of those, the
//! old value is needed. A write none of whose kept lanes is ever read needs no guard: the
//! new value serves every lane that runs it.
//!
//! Conservative where it cannot tell: an instruction that looks at other lanes needs the
//! old value; a write in another block than the value it keeps (a lane may pass around
//! that block) keeps all of its lanes; a join over a back edge forgets what the loop
//! redefines; a search that grows too long, or a lane table that overflows, keeps the
//! guard.
//!
//! `LARP_DEAD_OLD=1` (every program) or a list of program hashes turns it on; on RDNA 2 it is
//! on by default for the programs it was checked on in the game (`by_hash::DEAD_OLD_RDNA2`).

use crate::gfx10::Fields;
use crate::ir::{Program, Reg, Value};
use crate::structure::{Atom, Bool, Structured};
use std::collections::{HashMap, HashSet};

/// Steps one write's search may take before it gives up (and keeps the guard).
const MAX_STEPS: usize = 4096;


#[derive(Clone, Copy)]
enum Use {
    /// Instruction `i` of block `b`.
    Inst(usize, usize),
    /// Phi `k` of block `b`, through predecessor index `pred`.
    Phi(usize, usize, usize),
}

/// Whether `name` (with its fields) reads registers of lanes other than its own, or a
/// range of registers by M0: its reads of a value are reads in every lane.
fn crosses(name: &str, fields: &Fields) -> bool {
    if let Fields::Valu(v) = fields
        && v.dpp.is_some()
    {
        return true;
    }
    const CROSS: [&str; 9] =
        ["readlane", "readfirstlane", "writelane", "permlane", "swizzle", "permute", "dpp", "movrel", "mov_fed"];
    CROSS.iter().any(|c| name.contains(c))
}

/// Whether a write of `name` changes only part of a VGPR, so the rest of the old value
/// stays in every lane that runs it: SDWA with the other bits kept, 16-bit results, D16
/// loads.
fn partial(name: &str, fields: &Fields) -> bool {
    if let Fields::Valu(v) = fields
        && let Some(s) = v.sdwa
        && s.dst_sel < 6
    {
        return true;
    }
    if name.contains("d16") {
        return true;
    }
    let sixteen = ["_f16", "_i16", "_u16", "_b16"].iter().any(|c| name.contains(c));
    sixteen && !name.contains("pk_") && !name.ends_with("_f32_f16") && !name.contains("cvt_f32_f16")
}

/// The guarded writes (block, instruction) of `p` that may drop their guard: candidates
/// for which `candidate` holds and none of whose written registers' outside lanes are
/// read. `special` marks instructions the lowering treats as a whole (their reads count
/// in every lane).
pub(crate) fn find(
    p: &Program,
    st: &Structured,
    candidate: &dyn Fn(usize, usize) -> bool,
    special: &dyn Fn(usize, usize) -> bool,
) -> HashSet<(usize, usize)> {
    let mut out = HashSet::new();
    if p.blocks.iter().any(|b| matches!(b.exit, crate::ir::Exit::Indirect)) {
        return out;
    }
    let order = crate::ir::reverse_postorder(&p.blocks);
    let mut rpo = vec![usize::MAX; p.blocks.len()];
    for (k, &b) in order.iter().enumerate() {
        rpo[b] = k;
    }
    // Where each value is made, and who reads it.
    let mut def_block: HashMap<Value, usize> = HashMap::new();
    let mut uses: HashMap<Value, Vec<Use>> = HashMap::new();
    for (b, block) in p.blocks.iter().enumerate() {
        for (k, phi) in block.phis.iter().enumerate() {
            def_block.insert(phi.value, b);
            for (pred, &a) in phi.args.iter().enumerate() {
                uses.entry(a).or_default().push(Use::Phi(b, k, pred));
            }
        }
        for (i, inst) in block.insts.iter().enumerate() {
            for &(_, w) in &inst.writes {
                def_block.insert(w, b);
            }
            for &(_, r) in &inst.reads {
                uses.entry(r).or_default().push(Use::Inst(b, i));
            }
        }
    }
    let mut bools = st.bools.clone();
    let mut sens = Sensitive::new(p, st, &bools, &rpo);
    'writes: for (b, block) in p.blocks.iter().enumerate() {
        if rpo[b] == usize::MAX {
            continue;
        }
        for (i, inst) in block.insts.iter().enumerate() {
            let Some(g) = st.guards[b][i] else { continue };
            if !candidate(b, i) || partial(inst.name(), &inst.fields) {
                continue;
            }
            let ng = bools.not(g);
            let start = bools.and(st.reach[b], ng);
            let mut dead = true;
            for &(r, w) in &inst.writes {
                if !matches!(r, Reg::V(_)) || !kept_unread(p, st, &mut bools, &mut sens, &def_block, &uses, &rpo, special, w, r, start) {
                    dead = false;
                    break;
                }
            }
            if bools.overflowed() {
                break 'writes;
            }
            if dead {
                out.insert((b, i));
            }
        }
    }
    if bools.overflowed() {
        out.clear();
    }
    out
}

/// Whether the lanes `start` of value `w` (register `r`), which keep an old value there,
/// are never read before they are written.
#[allow(clippy::too_many_arguments)]
fn kept_unread(
    p: &Program,
    st: &Structured,
    bools: &mut crate::structure::Bools,
    sens: &mut Sensitive,
    def_block: &HashMap<Value, usize>,
    uses: &HashMap<Value, Vec<Use>>,
    rpo: &[usize],
    special: &dyn Fn(usize, usize) -> bool,
    w: Value,
    r: Reg,
    start: Bool,
) -> bool {
    kept_why(p, st, bools, sens, def_block, uses, rpo, special, w, r, start).is_none()
}

/// One value with lanes holding the old value: (value, register, lanes, kills). A kill
/// (block, guard) says that where a lane reads the value in a block the kill's block is on
/// every way to, inside the same loops, the lanes of that guard have written it.
type Item = (Value, Reg, Bool, Vec<(usize, Bool)>);

#[allow(clippy::too_many_arguments)]
fn kept_why(
    p: &Program,
    st: &Structured,
    bools: &mut crate::structure::Bools,
    sens: &mut Sensitive,
    def_block: &HashMap<Value, usize>,
    uses: &HashMap<Value, Vec<Use>>,
    rpo: &[usize],
    special: &dyn Fn(usize, usize) -> bool,
    w: Value,
    r: Reg,
    start: Bool,
) -> Option<String> {
    if start == Bool::FALSE {
        return None;
    }
    // Per value: the lanes and kills already followed.
    let mut seen: HashMap<Value, Vec<(Bool, Vec<(usize, Bool)>)>> = HashMap::new();
    let mut work: Vec<Item> = vec![(w, r, start, Vec::new())];
    // Lane masks (by a dword's value) with bits made from the old value in these lanes.
    let mut masks: Vec<(Value, Bool)> = Vec::new();
    let mut seen_masks: HashMap<Value, Bool> = HashMap::new();
    let mut steps = 0usize;
    loop {
        steps += 1;
        if steps > MAX_STEPS || bools.overflowed() {
            return Some("steps".into());
        }
        if let Some((m, t)) = masks.pop() {
            if let Some(&had) = seen_masks.get(&m) {
                if bools.implies(t, had) {
                    continue;
                }
                let all = bools.or(had, t);
                seen_masks.insert(m, all);
            } else {
                seen_masks.insert(m, t);
            }
            let mut found: Vec<(Value, Reg, Bool)> = Vec::new();
            if let Some(why) = mask_taint(p, st, bools, sens, uses, rpo, m, t, &mut found, &mut masks) {
                return Some(why);
            }
            work.extend(found.into_iter().map(|(v, r, c)| (v, r, c, Vec::new())));
            continue;
        }
        let Some((v, r, c, kills)) = work.pop() else { break };
        if c == Bool::FALSE {
            continue;
        }
        let entry = seen.entry(v).or_default();
        let mut covered = false;
        for (had, hk) in entry.iter() {
            if hk.iter().all(|k| kills.contains(k)) && bools.implies(c, *had) {
                covered = true;
                break;
            }
        }
        if covered {
            continue;
        }
        seen.get_mut(&v).expect("entry").push((c, kills.clone()));
        // The lanes still holding the old value where a lane in block `at` reads it.
        let at_block = |bools: &mut crate::structure::Bools, sens: &Sensitive, at: usize| {
            let mut x = c;
            for &(kb, kg) in &kills {
                if sens.covers(kb, at) {
                    let n = bools.not(kg);
                    x = bools.and(x, n);
                }
            }
            x
        };
        let Some(list) = uses.get(&v) else { continue };
        for &u in list {
            match u {
                Use::Phi(pb, k, pred) => {
                    let phi = &p.blocks[pb].phis[k];
                    let from = p.blocks[pb].preds[pred];
                    let ce = at_block(bools, sens, from);
                    let back = rpo[from] == usize::MAX || rpo[pb] == usize::MAX || rpo[from] >= rpo[pb];
                    let next = if back {
                        let head = rpo[pb];
                        if head == usize::MAX {
                            return Some("unreached".into());
                        }
                        bools.forget_where(ce, &|born| born >= head)
                    } else {
                        ce
                    };
                    work.push((phi.value, r, next, Vec::new()));
                }
                Use::Inst(ub, ui) => {
                    let inst = &p.blocks[ub].insts[ui];
                    let name = inst.name();
                    if crosses(name, &inst.fields) || special(ub, ui) {
                        return Some(format!("cross {name}"));
                    }
                    let cu = at_block(bools, sens, ub);
                    if cu == Bool::FALSE {
                        continue;
                    }
                    let operand = operand_regs(p, inst).contains(&r);
                    let rewrites = inst.write(r);
                    let mut t = bools.and(cu, st.reach[ub]);
                    if let Some(h) = st.guards[ub][ui] {
                        t = bools.and(t, h);
                    }
                    let read = operand || rewrites.is_none() || partial(name, &inst.fields);
                    if read && t != Bool::FALSE && bools.meet(&[(t, true)]) {
                        // The lanes that read it: what they make carries the old value on,
                        // where it is only computed with; anything else uses it.
                        if compare(inst) {
                            for &(r2, w2) in &inst.writes {
                                if matches!(r2, Reg::S(_)) {
                                    masks.push((w2, t));
                                }
                            }
                        } else if pure(inst) {
                            for &(r2, w2) in &inst.writes {
                                if r2 != r || operand || partial(name, &inst.fields) {
                                    work.push((w2, r2, t, Vec::new()));
                                }
                            }
                        } else {
                            return Some(format!("use {name}"));
                        }
                    }
                    if let Some(next) = rewrites {
                        // The old value of a later write of `r`: the lanes outside its guard
                        // keep it, and lanes that pass around its block.
                        let g2 = st.guards[ub][ui].unwrap_or(Bool::TRUE);
                        if def_block.get(&v) == Some(&ub) {
                            let ng = bools.not(g2);
                            let keep = bools.and(cu, ng);
                            work.push((next, r, keep, kills.clone()));
                        } else {
                            let mut k2 = kills.clone();
                            if def_block.get(&v).is_some_and(|&d| sens.covers(d, ub)) {
                                k2.push((ub, g2));
                            }
                            work.push((next, r, c, k2));
                        }
                    }
                }
            }
        }
    }
    None
}

/// Whether `inst` only computes VGPRs from its operands, lane by lane, with no other
/// effect: a vector ALU instruction or a load, writing VGPRs only. What it makes from a
/// lane's value stays in that lane.
fn pure(inst: &crate::ir::Inst) -> bool {
    let name = inst.name();
    let kind = match &inst.fields {
        Fields::Valu(_) => !name.contains("cmp") && !name.contains("readlane") && !name.contains("readfirstlane"),
        _ => {
            (name.contains("load") || name.starts_with("image_sample") || name.starts_with("image_gather")
                || name.starts_with("ds_read"))
                && !name.contains("atomic")
                && !name.contains("lds")
        }
    };
    kind && !inst.writes.is_empty() && inst.writes.iter().all(|&(r, _)| matches!(r, Reg::V(_)))
}

/// A vector compare writing a lane mask (and nothing else but VGPRs it does not have).
fn compare(inst: &crate::ir::Inst) -> bool {
    matches!(inst.fields, Fields::Valu(_))
        && inst.name().contains("cmp")
        && !inst.name().contains("class")
        && inst.writes.iter().all(|&(r, _)| matches!(r, Reg::S(_)))
}

/// Where each atom decides something: per atom, the places whose condition depends on it
/// (block entries, branches, guards), with the condition's change when the atom flips.
pub(crate) struct Sensitive {
    /// Per atom: (block, instruction or `usize::MAX` for the block's entry or exit,
    /// condition).
    at: HashMap<Atom, Vec<(usize, usize, Bool)>>,
    /// Per (atom, place): the lanes where the condition flips with the atom.
    flips: HashMap<(Atom, usize, usize, bool), Bool>,
    /// Per block, over the lanes' own branches: its immediate dominator (`usize::MAX`
    /// for the entry and unreached blocks) and its depth in that tree.
    idom: Vec<usize>,
    depth: Vec<usize>,
    /// Per block: the headers of the lanes' loops it lies in.
    loops: Vec<Vec<usize>>,
}

impl Sensitive {
    fn new(p: &Program, st: &Structured, bools: &crate::structure::Bools, rpo: &[usize]) -> Self {
        let mut at: HashMap<Atom, Vec<(usize, usize, Bool)>> = HashMap::new();
        let mut supports: HashMap<Bool, Vec<Atom>> = HashMap::new();
        let mut add = |x: Bool, b: usize, i: usize, at: &mut HashMap<Atom, Vec<(usize, usize, Bool)>>| {
            let sup = supports.entry(x).or_insert_with(|| bools.support(x)).clone();
            for a in sup {
                at.entry(a).or_default().push((b, i, x));
            }
        };
        for b in 0..p.blocks.len() {
            if rpo[b] == usize::MAX {
                continue;
            }
            add(st.reach[b], b, usize::MAX, &mut at);
            if let crate::structure::LaneExit::Branch { when, .. } = st.exits[b] {
                add(when, b, usize::MAX - 1, &mut at);
            }
            for i in 0..p.blocks[b].insts.len() {
                if let Some(g) = st.guards[b][i] {
                    add(g, b, i, &mut at);
                }
            }
        }
        let (idom, depth, loops) = lane_tree(p, st);
        Sensitive { at, flips: HashMap::new(), idom, depth, loops }
    }

    /// Whether every way a lane takes to block `u` passes block `x`, after any loop
    /// around `x` was entered: `x` dominates `u` in the lanes' graph and every loop of
    /// `x` contains `u`.
    fn covers(&self, x: usize, u: usize) -> bool {
        if self.depth[x] == usize::MAX || self.depth[u] == usize::MAX {
            return false;
        }
        let mut y = u;
        while self.depth[y] > self.depth[x] {
            y = self.idom[y];
        }
        y == x && self.loops[x].iter().all(|h| self.loops[u].contains(h))
    }
}

/// The lanes' graph (their own branches): immediate dominators, depths, loops.
fn lane_tree(p: &Program, st: &Structured) -> (Vec<usize>, Vec<usize>, Vec<Vec<usize>>) {
    let n = p.blocks.len();
    let succ = |b: usize| -> Vec<usize> {
        match st.exits[b] {
            crate::structure::LaneExit::Jump(t) => vec![t],
            crate::structure::LaneExit::Branch { taken, not_taken, .. } => vec![taken, not_taken],
            _ => Vec::new(),
        }
    };
    // Reverse postorder from block 0.
    let mut order = Vec::new();
    let mut state = vec![0u8; n];
    let mut stack: Vec<(usize, usize)> = vec![(0, 0)];
    state[0] = 1;
    while let Some(&mut (b, ref mut k)) = stack.last_mut() {
        let s = succ(b);
        if *k < s.len() {
            let t = s[*k];
            *k += 1;
            if state[t] == 0 {
                state[t] = 1;
                stack.push((t, 0));
            }
        } else {
            order.push(b);
            stack.pop();
        }
    }
    order.reverse();
    let mut pos = vec![usize::MAX; n];
    for (k, &b) in order.iter().enumerate() {
        pos[b] = k;
    }
    let mut preds: Vec<Vec<usize>> = vec![Vec::new(); n];
    for &b in &order {
        for t in succ(b) {
            preds[t].push(b);
        }
    }
    let mut idom = vec![usize::MAX; n];
    if !order.is_empty() {
        idom[order[0]] = order[0];
    }
    let mut changed = true;
    while changed {
        changed = false;
        for &b in order.iter().skip(1) {
            let mut new = usize::MAX;
            for &q in &preds[b] {
                if idom[q] == usize::MAX {
                    continue;
                }
                new = if new == usize::MAX {
                    q
                } else {
                    let (mut x, mut y) = (q, new);
                    while x != y {
                        while pos[x] > pos[y] {
                            x = idom[x];
                        }
                        while pos[y] > pos[x] {
                            y = idom[y];
                        }
                    }
                    x
                };
            }
            if new != idom[b] {
                idom[b] = new;
                changed = true;
            }
        }
    }
    let mut depth = vec![usize::MAX; n];
    for &b in &order {
        depth[b] = if idom[b] == b { 0 } else { depth[idom[b]] + 1 };
    }
    if let Some(&e) = order.first() {
        idom[e] = usize::MAX;
    }
    let dominates = |x: usize, mut y: usize| {
        while depth[y] != usize::MAX && depth[y] > depth[x] {
            y = idom[y];
        }
        y == x
    };
    let mut loops: Vec<Vec<usize>> = vec![Vec::new(); n];
    for &b in &order {
        for t in succ(b) {
            if depth[t] != usize::MAX && dominates(t, b) {
                // Back edge b -> t: the loop is t and what reaches b without t.
                let mut body = vec![t];
                let mut stack = vec![b];
                while let Some(x) = stack.pop() {
                    if body.contains(&x) {
                        continue;
                    }
                    body.push(x);
                    stack.extend(preds[x].iter().copied());
                }
                for x in body {
                    if !loops[x].contains(&t) {
                        loops[x].push(t);
                    }
                }
            }
        }
    }
    (idom, depth, loops)
}

/// Bits of lane mask `m` made from the old value in lanes `t`: follows the mask through
/// mask instructions and joins; a guard that flips with it in those lanes makes its
/// instruction's results carry the old value on (`work`); a block entry, a branch, a
/// scalar result or a guarded instruction with other effects that flips with it uses it.
#[allow(clippy::too_many_arguments)]
fn mask_taint(
    p: &Program,
    st: &Structured,
    bools: &mut crate::structure::Bools,
    sens: &mut Sensitive,
    uses: &HashMap<Value, Vec<Use>>,
    rpo: &[usize],
    m: Value,
    t: Bool,
    work: &mut Vec<(Value, Reg, Bool)>,
    masks: &mut Vec<(Value, Bool)>,
) -> Option<String> {
    for atom in [Atom::Lane(m), Atom::Phi(m)] {
        let Some(av) = bools.var(atom) else { continue };
        let places = sens.at.get(&atom).cloned().unwrap_or_default();
        for (b, i, x) in places {
            let key = (atom, b, i, true);
            let d = match sens.flips.get(&key) {
                Some(&d) => d,
                None => {
                    let hi = bools.compose(x, av, Bool::TRUE);
                    let lo = bools.compose(x, av, Bool::FALSE);
                    let d = bools.xor(hi, lo);
                    sens.flips.insert(key, d);
                    d
                }
            };
            let mut all = vec![(t, true), (d, true)];
            if i != usize::MAX && i != usize::MAX - 1 {
                all.push((st.reach[b], true));
            }
            if !bools.meet(&all) {
                continue;
            }
            if i >= usize::MAX - 1 {
                let what = if i == usize::MAX { "entry" } else { "branch" };
                let mdef = uses.iter().find_map(|_| None::<usize>);
                let _ = mdef;
                return Some(format!(
                    "mask decides control ({what} of block at {:#x}, mask {:?})",
                    p.blocks[b].offset, m
                ));
            }
            let inst = &p.blocks[b].insts[i];
            if !pure(inst) {
                return Some(format!("mask guards {}", inst.name()));
            }
            let mut lanes = bools.and(t, d);
            lanes = bools.and(lanes, st.reach[b]);
            for &(r2, w2) in &inst.writes {
                work.push((w2, r2, lanes));
            }
        }
    }
    let Some(list) = uses.get(&m) else { return None };
    for &u in list {
        match u {
            Use::Phi(pb, k, pred) => {
                let phi = &p.blocks[pb].phis[k];
                let from = p.blocks[pb].preds[pred];
                let next = if rpo[from] == usize::MAX || rpo[pb] == usize::MAX || rpo[from] >= rpo[pb] {
                    let head = rpo[pb];
                    if head == usize::MAX {
                        return Some("unreached".into());
                    }
                    bools.forget_where(t, &|born| born >= head)
                } else {
                    t
                };
                masks.push((phi.value, next));
            }
            Use::Inst(ub, ui) => {
                let inst = &p.blocks[ub].insts[ui];
                let name = inst.name();
                let as_exec = inst.reads.iter().any(|&(rr, vv)| {
                    vv == m && matches!(rr, Reg::S(c) if c == crate::ir::EXEC || c == crate::ir::EXEC + 1)
                });
                if as_exec && !inst.writes.iter().any(|&(rr, _)| matches!(rr, Reg::S(c) if c == crate::ir::EXEC || c == crate::ir::EXEC + 1)) {
                    // EXEC as every vector instruction reads it: its guard, looked at above.
                    continue;
                }
                if name.starts_with("s_cbranch") {
                    // Its per-lane form is the block's exit, looked at above.
                    continue;
                }
                const MASK_OPS: [&str; 16] = [
                    "s_and_b", "s_or_b", "s_xor_b", "s_andn2_b", "s_orn2_b", "s_nand_b", "s_nor_b", "s_xnor_b",
                    "s_not_b", "s_mov_b", "s_and_saveexec", "s_or_saveexec", "s_andn2_saveexec", "s_xor_saveexec",
                    "s_andn2_wrexec", "s_andn1_saveexec",
                ];
                if matches!(inst.fields, Fields::Sop { .. }) && MASK_OPS.iter().any(|o| name.starts_with(o)) {
                    for &(r2, w2) in &inst.writes {
                        if r2 == Reg::Scc {
                            if uses.get(&w2).is_some_and(|l| !l.is_empty()) {
                                return Some(format!("mask any-lane {name}"));
                            }
                        } else {
                            masks.push((w2, t));
                        }
                    }
                    continue;
                }
                if let Fields::Valu(_) = inst.fields
                    && !crosses(name, &inst.fields)
                    && !name.contains("cmp")
                {
                    // A lane select or carry in: the lane's bit, the lane's result.
                    let lanes = bools.and(t, st.reach[ub]);
                    for &(r2, w2) in &inst.writes {
                        if matches!(r2, Reg::V(_)) {
                            work.push((w2, r2, lanes));
                        } else if matches!(r2, Reg::S(_)) {
                            masks.push((w2, lanes));
                        } else {
                            return Some(format!("mask into {name}"));
                        }
                    }
                    continue;
                }
                if compare(inst) {
                    // A compare under this mask as its EXEC writes its lanes only: the
                    // guard check above covers it.
                    continue;
                }
                return Some(format!("mask used by {name}"));
            }
        }
    }
    None
}

/// Whether `name` adds into its destination (`d = a * b + d`): the destination's old value
/// is an operand, though the instruction encoding lists only the sources.
fn accumulates(name: &str) -> bool {
    name.starts_with("v_mac_") || name.starts_with("v_fmac_") || name.starts_with("v_pk_fmac_")
        || name.contains("dot2c") || name.contains("dot4c") || name.contains("dot8c")
}

/// The registers `inst` computes with: [`crate::ir::operand_reads`], plus the destination of
/// an accumulating instruction (missing there, so a kept old value added into an
/// accumulator looked overwritten, not read: the wrong drops the shadow test found).
fn operand_regs(p: &Program, inst: &crate::ir::Inst) -> Vec<Reg> {
    let mut regs = crate::ir::operand_reads(p, inst);
    if accumulates(inst.name()) {
        regs.extend(inst.writes.iter().map(|&(r, _)| r).filter(|r| matches!(r, Reg::V(_))));
    }
    regs
}

#[cfg(test)]
mod tests {
    use super::{accumulates, crosses, partial};
    use crate::gfx10::Fields;

    fn plain() -> Fields {
        Fields::Sopp { imm: 0 }
    }

    #[test]
    fn accumulating_writes_read_their_old_value() {
        for name in ["v_mac_f32", "v_fmac_f32", "v_pk_fmac_f16", "v_dot2c_f32_f16", "v_dot4c_i32_i8"] {
            assert!(accumulates(name), "{name}");
        }
        for name in ["v_fma_f32", "v_add_f32", "v_mul_f32", "v_mad_u32_u24"] {
            assert!(!accumulates(name), "{name}");
        }
    }

    #[test]
    fn cross_lane_reads_keep_the_old_value() {
        for name in ["v_readlane_b32", "v_readfirstlane_b32", "v_writelane_b32", "v_permlane16_b32", "v_swizzle_b32", "v_movrel_b32", "v_dpp8_b32", "v_mov_fed_b32"] {
            assert!(crosses(name, &plain()), "{name}");
        }
        assert!(!crosses("v_add_f32", &plain()));
        assert!(!crosses("v_mul_f32", &plain()));
    }

    #[test]
    fn partial_writes_keep_the_old_value() {
        for name in ["v_add_f16", "v_mul_i16", "v_cvt_u16_f32", "v_load_d16_b32", "v_cvt_f16_f32"] {
            assert!(partial(name, &plain()), "{name}");
        }
        for name in ["v_add_f32", "v_pk_fmac_f16", "v_cvt_f32_f16"] {
            assert!(!partial(name, &plain()), "{name}");
        }
    }
}

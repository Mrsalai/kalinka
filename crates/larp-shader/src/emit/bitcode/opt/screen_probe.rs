//! Share arithmetic across branches in the screen-probe ray activation shader.
//!
//! Adapted from conewaffler's global code motion pass and tests in larp,
//! https://github.com/conewaffler/larp/commit/0c35161fad8756bc0384b27d15c155ea23515e6f.
//! The caller selects the compute shader by hash. This keeps the existing
//! optimizer mask and skips unrelated programs.

use super::*;

impl Module {
    /// Run after ordinary clean-up. Only live instructions still have valid
    /// function indices after unused declarations have been removed.
    pub(crate) fn reuse_screen_probe_values(&mut self, passes: u32) {
        if self.blocks.len() < 2 || passes & (REUSE | DEAD) != (REUSE | DEAD) {
            return;
        }
        let effects = self.effects();
        let cfg = self.opt_config_for(passes, crate::emit::by_hash::current_opt_profile());
        if self.place_values(passes, &effects, cfg) {
            self.merge(passes & REUSE, cfg);
            self.drop_dead();
        }
    }

    fn is_speculatable_pure_call(&self, name: &str, args: &[V]) -> bool {
        let opcode = || args.first().and_then(|&arg| self.int_value(arg));
        match name.split('.').next().unwrap_or(name) {
            "unary" => matches!(opcode(), Some(6..=30)),
            "binary" => matches!(opcode(), Some(35..=40)),
            "unaryBits" | "tertiary" | "quaternary" | "isSpecialFloat" | "legacyF16ToF32"
            | "legacyF32ToF16" | "bitcastI16toF16" | "bitcastF16toI16" | "makeDouble"
            | "splitDouble" | "dot2AddHalf" | "dot2" | "dot3" | "dot4" => true,
            _ => false,
        }
    }

    /// Whether instruction `i` gives the same value wherever it runs and
    /// cannot trap there: arithmetic but integer division and remainder (a
    /// divisor a branch kept from zero would no longer be), compares,
    /// selects, field extracts, casts but a float to integer one (not
    /// defined out of range, so it stays behind the branch that guards it)
    /// and the math calls [`Self::is_speculatable_pure_call`] takes. No
    /// memory, no handle, no wave operation, no derivative. A shift by the
    /// width or more has no defined result but does not trap, and each
    /// reader reads it where it read it before.
    fn placeable(&self, effects: &[Effect], i: u32) -> bool {
        if self.class(effects, i) != Effect::Pure {
            return false;
        }
        match &self.insts[i as usize].op {
            Op::Bin(b, ..) => !matches!(b, Bin::UDiv | Bin::SDiv | Bin::URem),
            Op::Cast(c, _) => !matches!(c, Cast::FpToUi | Cast::FpToSi),
            Op::Cmp(..) | Op::Select(..) | Op::Extract(..) => true,
            Op::Call(f, args) => {
                let full = self.funcs[*f as usize].name.as_str();
                full.strip_prefix("dx.op.")
                    .is_some_and(|name| self.is_speculatable_pure_call(name, args))
            }
            _ => false,
        }
    }

    /// Whether the call of `f` reads each operand in the lane that runs it
    /// and in no other, so that an operand may be made in the call's own
    /// block: the math calls of [`Self::is_speculatable_pure_call`], the
    /// reads and writes of memory and of textures at a place or an
    /// explicit level, handles, ray queries, and the wave operations over
    /// the lanes that run the call. Any other call is taken to read other
    /// lanes: a read of a named lane or of the quad, a sample or a level
    /// of detail that takes derivatives, a derivative, and every call not
    /// named here.
    fn reads_own_lane(&self, f: u32, args: &[V]) -> bool {
        let Some(name) = self.funcs[f as usize].name.strip_prefix("dx.op.") else {
            return false;
        };
        if self.is_speculatable_pure_call(name, args) {
            return true;
        }
        let base = name.split('.').next().unwrap_or(name);
        matches!(
            base,
            "bufferLoad"
                | "bufferStore"
                | "rawBufferLoad"
                | "rawBufferStore"
                | "textureLoad"
                | "textureStore"
                | "textureGather"
                | "textureGatherCmp"
                | "sampleLevel"
                | "sampleGrad"
                | "sampleCmpLevelZero"
                | "sampleCmpLevel"
                | "getDimensions"
                | "cbufferLoadLegacy"
                | "createHandle"
                | "createHandleFromHeap"
                | "createHandleFromBinding"
                | "annotateHandle"
                | "atomicBinOp"
                | "atomicCompareExchange"
                | "waveReadLaneFirst"
                | "waveActiveOp"
                | "waveActiveBit"
                | "waveActiveAllEqual"
                | "waveActiveBallot"
                | "waveAllTrue"
                | "waveAnyTrue"
                | "waveAllOp"
                | "wavePrefixOp"
                | "allocateRayQuery"
                | "barrier"
        ) || base.starts_with("rayQuery_")
    }

    /// Places every [`Self::placeable`] instruction once, between its
    /// operands and its readers. First up, to the block that makes the
    /// last of its operands (never into a loop it was not in): the same
    /// arithmetic made again in sibling branches then stands in one block,
    /// and [`REUSE`] makes it one value. Then down, to the lowest block
    /// that dominates every reader, or the one above that in the fewest
    /// loops (never into a loop the upper place was not in): a value one
    /// branch reads is made in that branch and crosses no other block.
    /// What a call reads does not go down unless the call is known to
    /// read its operands in its own lane alone ([`Self::reads_own_lane`]):
    /// a read of another lane (`waveReadLaneAt`, the quad reads) and a
    /// call that takes a derivative of its operand (`sample`,
    /// `sampleCmp`, `calculateLOD`, the derivatives) read it in lanes
    /// that may not run the reader's block, and those have the value only
    /// where every lane made it.
    ///
    /// Exact: only moves, of instructions whose value does not depend on
    /// where they run and that cannot trap; each stays below its operands
    /// and above its readers, so every reader gets the value it got.
    /// After C. Click, "Global code motion / global value numbering"
    /// (PLDI 1995). Returns whether anything moved.
    fn place_values(&mut self, passes: u32, effects: &[Effect], cfg: OptConfig) -> bool {
        let n = self.blocks.len();
        let tree = self.dominator_tree();
        // Per block: the natural loops it is in, one bit each.
        let mut loops = vec![0u64; n];
        let mut count = 0u32;
        for &h in &tree.order {
            let mut stack: Vec<usize> = tree.preds[h]
                .iter()
                .copied()
                .filter(|&p| Self::dominates(&tree.idom, h, p))
                .collect();
            if stack.is_empty() {
                continue;
            }
            if count == u64::BITS {
                return false;
            }
            let bit = 1u64 << count;
            count += 1;
            loops[h] |= bit;
            while let Some(b) = stack.pop() {
                if loops[b] & bit == 0 {
                    loops[b] |= bit;
                    stack.extend(&tree.preds[b]);
                }
            }
        }
        let mut placeable = vec![false; self.insts.len()];
        for &b in &tree.order {
            for &i in &self.blocks[b].body {
                placeable[i as usize] = self.placeable(effects, i);
            }
        }
        let block_of = |m: &Self| {
            let mut def_block = vec![usize::MAX; m.insts.len()];
            for &b in &tree.order {
                for &i in m.blocks[b].phis.iter().chain(&m.blocks[b].body) {
                    def_block[i as usize] = b;
                }
            }
            def_block
        };
        // Up: to the block of the operand made last.
        let mut def_block = block_of(self);
        let mut changed = false;
        for &b in &tree.order[1..] {
            let body = std::mem::take(&mut self.blocks[b].body);
            let mut keep = Vec::with_capacity(body.len());
            for i in body {
                let mut target = None::<usize>;
                let mut ok = placeable[i as usize];
                if ok {
                    for_each_operand(&self.insts[i as usize].op, |v| {
                        if let V::Inst(d) = v {
                            let db = def_block[d as usize];
                            if db == usize::MAX {
                                ok = false;
                            } else if target.is_none_or(|t| tree.depth[db] > tree.depth[t]) {
                                target = Some(db);
                            }
                        }
                    });
                }
                match target {
                    Some(to) if ok && to != b && loops[to] & !loops[b] == 0 => {
                        def_block[i as usize] = to;
                        // After everything there: its operands, and what
                        // moved up before it.
                        self.blocks[to].body.push(i);
                        changed = true;
                    }
                    _ => keep.push(i),
                }
            }
            self.blocks[b].body = keep;
        }
        // Equal instructions that now stand in one block, or one above the
        // other, are one.
        if changed {
            self.merge(passes & REUSE, cfg);
        }
        // Down: per instruction, the instructions that read it, and the
        // blocks that read it at their end (a branch, or a join of a block
        // below).
        let mut def_block = block_of(self);
        let mut readers: Vec<Vec<u32>> = vec![Vec::new(); self.insts.len()];
        let mut ends: Vec<Vec<usize>> = vec![Vec::new(); self.insts.len()];
        let mut stays = vec![false; self.insts.len()];
        for &b in &tree.order {
            for &p in &self.blocks[b].phis {
                if let Op::Phi(incoming) = &self.insts[p as usize].op {
                    for &(v, from) in incoming {
                        if let V::Inst(d) = v {
                            ends[d as usize].push(from);
                        }
                    }
                }
            }
            for &i in &self.blocks[b].body {
                let across = matches!(&self.insts[i as usize].op, Op::Call(f, args)
                    if !self.reads_own_lane(*f, args));
                for_each_operand(&self.insts[i as usize].op, |v| {
                    if let V::Inst(d) = v {
                        readers[d as usize].push(i);
                        if across {
                            stays[d as usize] = true;
                        }
                    }
                });
            }
            if let Some(Term::CondBr(V::Inst(c), ..)) = self.blocks[b].term {
                ends[c as usize].push(b);
            }
        }
        // Blocks from the bottom, instructions from the end: a reader has
        // its new place before what it reads looks for its own.
        for &b in tree.order.iter().rev() {
            let body = std::mem::take(&mut self.blocks[b].body);
            let mut keep = Vec::with_capacity(body.len());
            for &i in body.iter().rev() {
                let mut low = None::<usize>;
                let mut ok = placeable[i as usize] && !stays[i as usize];
                if ok {
                    let read_in = readers[i as usize].iter().map(|&r| def_block[r as usize]);
                    for u in ends[i as usize].iter().copied().chain(read_in) {
                        if u == usize::MAX || tree.idom[u] == usize::MAX {
                            ok = false;
                            break;
                        }
                        low = Some(low.map_or(u, |l| tree.common(l, u)));
                    }
                }
                let Some(low) = low.filter(|_| ok) else {
                    keep.push(i);
                    continue;
                };
                // From there up to the old place: the lowest block in the
                // fewest loops.
                let (mut best, mut at) = (low, low);
                while at != b {
                    let up = tree.idom[at];
                    if up == at {
                        // The old place is not above the readers: it stays.
                        best = b;
                        break;
                    }
                    at = up;
                    if loops[at].count_ones() < loops[best].count_ones() {
                        best = at;
                    }
                }
                if best == b || loops[best] & !loops[b] != 0 {
                    keep.push(i);
                } else {
                    def_block[i as usize] = best;
                    // That block is done: the value goes first there,
                    // before its readers and before the readers that came
                    // down ahead of it.
                    self.blocks[best].body.insert(0, i);
                    changed = true;
                }
            }
            keep.reverse();
            self.blocks[b].body = keep;
        }
        changed
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    struct Kit {
        m: Module,
        b: usize,
    }

    fn kit() -> Kit {
        let mut m = Module::default();
        let void = m.void();
        let main_ty = m.func_ty(void, vec![]);
        m.ptr(main_ty);
        m.function("main", main_ty, None, true);
        let b = m.new_block();
        Kit { m, b }
    }

    /// The block whose body holds `v` (`usize::MAX`: none).
    fn values_block_of(m: &Module, v: V) -> usize {
        let V::Inst(id) = v else { return usize::MAX };
        (0..m.blocks.len())
            .find(|&b| m.blocks[b].body.contains(&id))
            .unwrap_or(usize::MAX)
    }

    /// `m` after [`Module::place_values`] and the [`REUSE`] that follows
    /// it, whatever share of it they make one.
    fn values_placed(mut m: Module) -> Module {
        let effects = m.effects();
        let cfg = m.opt_config_for(REUSE, crate::emit::by_hash::current_opt_profile());
        m.place_values(REUSE, &effects, cfg);
        m.merge(REUSE, cfg);
        m.drop_dead_insts(&effects);
        m
    }

    /// Runs `m` from its entry with every load reading `input`, and gives
    /// what the stores wrote, in order. Integer code only; a value read
    /// before it is made and a division by zero panic.
    fn values_run(m: &Module, input: u32) -> Vec<u32> {
        let mut val: HashMap<u32, u32> = HashMap::new();
        let mut stored = Vec::new();
        let (mut at, mut from) = (0usize, usize::MAX);
        for _ in 0..10_000 {
            let get = |val: &HashMap<u32, u32>, v: V| match v {
                V::Inst(i) => *val
                    .get(&i)
                    .unwrap_or_else(|| panic!("%{i} read before it was made")),
                _ => m.int_value(v).expect("an integer constant") as u32,
            };
            let joined: Vec<(u32, u32)> = m.blocks[at]
                .phis
                .iter()
                .map(|&p| {
                    let Op::Phi(incoming) = &m.insts[p as usize].op else {
                        panic!("a join")
                    };
                    let way = incoming
                        .iter()
                        .find(|x| x.1 == from)
                        .expect("a value for the way in");
                    (p, get(&val, way.0))
                })
                .collect();
            val.extend(joined);
            for &i in &m.blocks[at].body {
                let r = match &m.insts[i as usize].op {
                    Op::Load(_) => input,
                    Op::Store(_, v) => {
                        stored.push(get(&val, *v));
                        continue;
                    }
                    Op::Bin(op, a, b) => {
                        let (a, b) = (get(&val, *a), get(&val, *b));
                        match op {
                            Bin::Add => a.wrapping_add(b),
                            Bin::Mul => a.wrapping_mul(b),
                            Bin::And => a & b,
                            Bin::Or => a | b,
                            Bin::Xor => a ^ b,
                            Bin::UDiv => a.checked_div(b).expect("a division by zero ran"),
                            other => panic!("not evaluated: {other:?}"),
                        }
                    }
                    Op::Cmp(p, a, b) => {
                        let (a, b) = (get(&val, *a), get(&val, *b));
                        u32::from(match *p {
                            pred::NE => a != b,
                            pred::EQ => a == b,
                            pred::IUGT => a > b,
                            pred::IULT => a < b,
                            other => panic!("predicate {other}"),
                        })
                    }
                    other => panic!("not evaluated: {other:?}"),
                };
                val.insert(i, r);
            }
            from = at;
            at = match m.blocks[at].term {
                Some(Term::Br(t)) => t,
                Some(Term::CondBr(c, t, f)) => {
                    if get(&val, c) != 0 {
                        t
                    } else {
                        f
                    }
                }
                _ => return stored,
            };
        }
        panic!("the module did not end");
    }

    struct ValuesTree {
        m: Module,
        /// `x + 1` in the two siblings.
        plus: [V; 2],
        /// The product of the loop's count one sibling alone reads.
        product: V,
        /// The division one sibling guards.
        quotient: V,
        /// What the latch makes of values from before the loop.
        before_loop: V,
        /// What the latch makes of the loop's count.
        in_loop: V,
        blocks: [usize; 7],
    }

    /// A search tree in a loop, as the console code has it. The entry reads
    /// `x`; the header counts `i` to 3; `test` makes a product of `i` that
    /// only `left` reads and branches on `x`'s low bit; `left` and `right`
    /// each make `x + 1` again (and `wide` more times a sum `x + 2`,
    /// `x + 3`, ... and its square, which they store), and `right`
    /// divides by `x` (it runs only where `x`
    /// is odd, so not zero); the latch stores what they joined plus a sum
    /// of `x` made in the loop; the exit stores `i`.
    fn values_tree(wide: u32) -> ValuesTree {
        let mut k = kit();
        let i32t = k.m.int(32);
        let ptr = k.m.global("varying", i32t, 3);
        let entry = k.b;
        let [header, test, left, right, latch, exit] = [(); 6].map(|()| k.m.new_block());
        let (zero, one, three, seven) = (k.m.i32(0), k.m.i32(1), k.m.i32(3), k.m.i32(7));
        let x = k.m.load(entry, ptr);
        k.m.terminate(entry, Term::Br(header));
        let i = k.m.phi(header, i32t);
        let more = k.m.cmp(header, pred::IULT, i, three);
        k.m.terminate(header, Term::CondBr(more, test, exit));
        let product = k.m.bin(test, Bin::Mul, i, seven);
        let low = k.m.bin(test, Bin::And, x, one);
        let odd = k.m.cmp(test, pred::NE, low, zero);
        k.m.terminate(test, Term::CondBr(odd, right, left));
        let side = |k: &mut Kit, b: usize| {
            let plus = k.m.bin(b, Bin::Add, x, one);
            for n in 0..wide {
                let step = k.m.i32(2 + n);
                let more = k.m.bin(b, Bin::Add, x, step);
                let twice = k.m.bin(b, Bin::Mul, more, more);
                k.m.store(b, ptr, twice);
            }
            plus
        };
        let plus_l = side(&mut k, left);
        let sum_l = k.m.bin(left, Bin::Add, plus_l, product);
        k.m.terminate(left, Term::Br(latch));
        let plus_r = side(&mut k, right);
        let quotient = k.m.bin(right, Bin::UDiv, seven, x);
        let sum_r = k.m.bin(right, Bin::Add, plus_r, quotient);
        k.m.terminate(right, Term::Br(latch));
        let joined = k.m.phi(latch, i32t);
        k.m.set_phi(joined, vec![(sum_l, left), (sum_r, right)]);
        let before_loop = k.m.bin(latch, Bin::Xor, x, three);
        let in_loop = k.m.bin(latch, Bin::Add, before_loop, i);
        let out = k.m.bin(latch, Bin::Add, joined, in_loop);
        k.m.store(latch, ptr, out);
        let next = k.m.bin(latch, Bin::Add, i, one);
        k.m.terminate(latch, Term::Br(header));
        k.m.set_phi(i, vec![(zero, entry), (next, latch)]);
        k.m.store(exit, ptr, i);
        k.m.terminate(exit, Term::Ret);
        ValuesTree {
            m: k.m,
            plus: [plus_l, plus_r],
            product,
            quotient,
            before_loop,
            in_loop,
            blocks: [entry, header, test, left, right, latch, exit],
        }
    }

    /// The `x + 1` both siblings make becomes one instruction above the
    /// loop its operand is outside of; the product one sibling reads goes
    /// down into it; a division stays behind its branch; what reads only
    /// values from before the loop is made before the loop and does not go
    /// back into it; what reads the loop's count stays in the loop.
    #[test]
    fn values_are_placed_once_between_their_operands_and_their_readers() {
        let t = values_tree(0);
        let [entry, _header, _test, left, right, latch, _exit] = t.blocks;
        let m = values_placed(t.m);
        let made: Vec<usize> = t
            .plus
            .iter()
            .map(|&v| values_block_of(&m, v))
            .filter(|&b| b != usize::MAX)
            .collect();
        assert_eq!(made, [entry], "one x + 1, above the loop");
        assert_eq!(
            values_block_of(&m, t.product),
            left,
            "read by one sibling: made there"
        );
        assert_eq!(
            values_block_of(&m, t.quotient),
            right,
            "a division stays behind its branch"
        );
        assert_eq!(
            values_block_of(&m, t.before_loop),
            entry,
            "not back into the loop"
        );
        assert_eq!(
            values_block_of(&m, t.in_loop),
            latch,
            "reads the loop's count"
        );
        m.write();
    }

    /// Placement is exact: for every input the stores write what they
    /// wrote without it. The division by `x` never runs where `x` is even
    /// (zero included), and no value is read before it is made.
    #[test]
    fn value_placement_stores_what_the_module_stored() {
        for wide in [0, 6] {
            let plain = values_tree(wide).m;
            let placed = values_placed(values_tree(wide).m);
            for input in (0..64).chain([u32::MAX, u32::MAX - 1, 0x8000_0000, 12345]) {
                let want = values_run(&plain, input);
                assert_eq!(
                    want.len(),
                    4 + 3 * wide as usize,
                    "three rounds and the exit"
                );
                assert_eq!(
                    values_run(&placed, input),
                    want,
                    "input {input}, wide {wide}"
                );
            }
        }
    }

    #[test]
    fn screen_probe_cleanup_preserves_stores_and_respects_disabled_passes() {
        let plain = values_tree(6).m;
        for passes in [DEAD, REUSE, DEAD | REUSE | FOLD | FACTS | FIXED] {
            let mut placed = values_tree(6).m;
            placed.reuse_screen_probe_values(passes);
            if passes & (REUSE | DEAD) != (REUSE | DEAD) {
                assert_eq!(placed.write(), plain.write());
            } else {
                assert_ne!(placed.write(), plain.write());
            }
            for input in [0, 1, 2, 7, u32::MAX] {
                assert_eq!(values_run(&placed, input), values_run(&plain, input));
            }
        }
    }

    /// What a read of another lane reads does not go down: the product is
    /// made above a per-lane branch, by every lane, and read below it from
    /// a lane that may not have taken the branch. The same product read by
    /// this lane's own arithmetic goes down to its reader.
    #[test]
    fn value_placement_keeps_what_another_lane_reads_above_the_branch() {
        for across in [true, false] {
            let mut k = kit();
            let i32t = k.m.int(32);
            let ptr = k.m.global("varying", i32t, 3);
            let at_ty = k.m.func_ty(i32t, vec![i32t, i32t, i32t]);
            k.m.ptr(at_ty);
            let read_at = k.m.function(
                "dx.op.waveReadLaneAt.i32",
                at_ty,
                Some(Attr::NoUnwind),
                false,
            );
            let entry = k.b;
            let [then, end] = [(); 2].map(|()| k.m.new_block());
            let (zero, one, seven, code) = (k.m.i32(0), k.m.i32(1), k.m.i32(7), k.m.i32(117));
            let x = k.m.load(entry, ptr);
            let product = k.m.bin(entry, Bin::Mul, x, seven);
            let low = k.m.bin(entry, Bin::And, x, one);
            let c = k.m.cmp(entry, pred::NE, low, zero);
            k.m.terminate(entry, Term::CondBr(c, then, end));
            let read = if across {
                k.m.call(then, read_at, vec![code, product, zero])
            } else {
                k.m.bin(then, Bin::Add, product, one)
            };
            k.m.store(then, ptr, read);
            k.m.terminate(then, Term::Br(end));
            k.m.terminate(end, Term::Ret);
            let m = values_placed(k.m);
            let want = if across { entry } else { then };
            assert_eq!(values_block_of(&m, product), want, "across {across}");
            m.write();
        }
    }
}

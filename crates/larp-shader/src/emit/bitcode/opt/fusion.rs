//! Fuse consecutive diamonds that repeat a raw SRV lookup under the same mask.
use super::*;

impl Module {
    // A branch sometimes fetches a descriptor also fetched at the join.
    // Move only a matching, mandatory prefix. No new lane accesses memory.
    pub(super) fn share_join_reads(&mut self) -> bool {
        if self.blocks.len() < 4 {
            return false;
        }
        let effects = self.effects();
        let mut incoming = vec![0usize; self.blocks.len()];
        for b in &self.blocks {
            for &to in successors(b.term).iter() {
                incoming[to] += 1
            }
        }
        let mut changed = false;
        for head in 0..self.blocks.len() {
            let Some(Term::CondBr(_, a, b)) = self.blocks[head].term else {
                continue;
            };
            let Some(Term::Br(join)) = self.blocks[a].term else {
                continue;
            };
            if a == b
                || [a, b, join].contains(&0)
                || [a, b, join].contains(&head)
                || join == a
                || join == b
                || incoming[a] != 1
                || incoming[b] != 1
                || incoming[join] != 2
                || !matches!(self.blocks[b].term,Some(Term::Br(x)) if x==join)
                || [a, b].iter().any(|&i| {
                    !self.blocks[i].phis.is_empty()
                        || self.blocks[i]
                            .body
                            .iter()
                            .any(|&id| self.has_effect(&effects, id))
                })
            {
                continue;
            }
            for arm in [a, b] {
                let mut matched = Vec::new();
                let mut loads = 0;
                let mut take = 0;
                for (&left, &right) in self.blocks[arm]
                    .body
                    .iter()
                    .zip(&self.blocks[join].body)
                    .take(24)
                {
                    let x = &self.insts[left as usize];
                    let y = &self.insts[right as usize];
                    if x.ty != y.ty {
                        break;
                    }
                    let read = self.raw_srv_load(right).is_some();
                    let ok = match &y.op {
                        Op::Bin(..)
                        | Op::Cast(..)
                        | Op::Select(..)
                        | Op::Cmp(..)
                        | Op::Extract(..) => true,
                        Op::Call(f, _) => {
                            read || matches!(
                                self.funcs[*f as usize].name.as_str(),
                                "dx.op.binary.i32"
                                    | "dx.op.createHandleFromHeap"
                                    | "dx.op.annotateHandle"
                            )
                        }
                        _ => false,
                    };
                    if !ok {
                        break;
                    }
                    let mut op = x.op.clone();
                    map_operands(&mut op, |v| {
                        matched
                            .iter()
                            .find_map(|&(old, new)| if old == v { Some(new) } else { None })
                            .unwrap_or(v)
                    });
                    if op != y.op {
                        break;
                    }
                    matched.push((V::Inst(left), V::Inst(right)));
                    if read {
                        loads += 1;
                        take = matched.len();
                    }
                }
                if loads < 2 {
                    continue;
                }
                // Exact operand equality implies every external input already
                // dominates the split. Join phis cannot match a branch input.
                let mut repl = vec![None; self.insts.len()];
                for &(old, new) in &matched[..take] {
                    let V::Inst(i) = old else { unreachable!() };
                    repl[i as usize] = Some(new);
                }
                let prefix: Vec<_> = self.blocks[join].body.drain(..take).collect();
                self.blocks[head].body.extend(prefix);
                self.blocks[arm].body.drain(..take);
                self.rewrite_values(&repl);
                changed = true;
                break;
            }
        }
        changed
    }

    pub(super) fn fuse_guarded_reads(&mut self) -> bool {
        if self.blocks.len() < 7 {
            return false;
        }
        let effects = self.effects();
        let mut incoming = vec![0usize; self.blocks.len()];
        for b in &self.blocks {
            for &to in successors(b.term).iter() {
                incoming[to] += 1;
            }
        }
        let mut changed = false;
        for head in 0..self.blocks.len() {
            // Keep the earlier arms and the last join. Their incoming counts
            // stay unchanged. Removed blocks have no remaining predecessors.
            for _ in 0..7 {
                let Some(Term::CondBr(test, a, b)) = self.blocks[head].term else {
                    break;
                };
                let Some(Term::Br(mid)) = self.blocks[a].term else {
                    break;
                };
                let Some(Term::CondBr(test2, c, d)) = self.blocks[mid].term else {
                    break;
                };
                if test != test2 {
                    break;
                }
                let Some(Term::Br(end)) = self.blocks[c].term else {
                    break;
                };
                let ids = [head, a, b, mid, c, d, end];
                if ids.iter().enumerate().any(|(i, k)| ids[..i].contains(k))
                    || ids[1..].contains(&0)
                    || incoming[mid] != 2
                    || incoming[end] != 2
                    || !matches!(self.blocks[b].term,Some(Term::Br(x)) if x==mid)
                    || !matches!(self.blocks[d].term,Some(Term::Br(x)) if x==end)
                    || [a, b, c, d]
                        .iter()
                        .any(|&i| incoming[i] != 1 || !self.blocks[i].phis.is_empty())
                {
                    break;
                }
                let safe = |i: u32| match &self.insts[i as usize].op {
                    Op::Bin(..) | Op::Cmp(..) | Op::Cast(..) | Op::Extract(..) | Op::Select(..) => {
                        true
                    }
                    Op::Call(f, _) => {
                        effects[*f as usize] == Effect::Pure || self.raw_srv_load(i).is_some()
                    }
                    _ => false,
                };
                if [a, b, c, d, mid]
                    .iter()
                    .any(|&i| !self.blocks[i].body.iter().copied().all(safe))
                {
                    break;
                }
                let reads = |i: usize| {
                    self.blocks[i]
                        .body
                        .iter()
                        .any(|&j| self.raw_srv_load(j).is_some())
                };
                if !(reads(a) && reads(c) || reads(b) && reads(d)) {
                    break;
                }
                // The second arms and their phi inputs must be independent of
                // the join moving below them. Include direct phi-to-phi uses.
                let middle = &self.blocks[mid];
                let blocked: HashSet<_> = middle.phis.iter().chain(&middle.body).copied().collect();
                let mut depends = false;
                for &id in self.blocks[c]
                    .body
                    .iter()
                    .chain(&self.blocks[d].body)
                    .chain(&self.blocks[end].phis)
                {
                    super::super::for_each_operand(&self.insts[id as usize].op, |v| {
                        if let V::Inst(i) = v {
                            depends |= blocked.contains(&i);
                        }
                    });
                }
                if depends {
                    break;
                }
                for &i in &self.blocks[end].phis {
                    let Op::Phi(edges) = &mut self.insts[i as usize].op else {
                        unreachable!()
                    };
                    for (_, pred) in edges {
                        *pred = if *pred == c {
                            a
                        } else {
                            debug_assert_eq!(*pred, d);
                            b
                        };
                    }
                }
                for (early, late) in [(a, c), (b, d)] {
                    let extra = std::mem::take(&mut self.blocks[late]);
                    self.blocks[early].body.extend(extra.body);
                    self.blocks[early].term = Some(Term::Br(end));
                }
                let mut join = std::mem::take(&mut self.blocks[mid]);
                join.phis.append(&mut self.blocks[end].phis);
                join.body.append(&mut self.blocks[end].body);
                join.term = self.blocks[end].term;
                self.blocks[end] = join;
                changed = true;
            }
        }
        changed
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::emit::shader::Shader;
    #[test]
    fn guarded_srv_chain() {
        for mode in [
            "ok",
            "store",
            "address",
            "phi",
            "condition",
            "barrier",
            "wave",
            "none",
        ] {
            let mut s = Shader::new(false);
            let e = s.entry;
            let h = s.root_srv_handle(3);
            let p = s.m.global("out", s.t.i32, 3);
            let z = s.m.i32(0);
            let x = s.m.load(e, p);
            let test = s.m.cmp(e, pred::NE, x, z);
            let other = s.m.cmp(e, pred::EQ, x, z);
            let mut head = e;
            let mut prev = z;
            let mut first = 0;
            for step in 0..2 {
                let (a, b, j) = (s.m.new_block(), s.m.new_block(), s.m.new_block());
                if step == 0 {
                    first = a;
                }
                let cond = if step == 1 && mode == "condition" {
                    other
                } else {
                    test
                };
                s.m.terminate(head, Term::CondBr(cond, a, b));
                let at = if step == 1 && mode == "address" {
                    prev
                } else {
                    x
                };
                let mask = s.m.i8(1);
                let undef = s.m.undef(s.t.i32);
                let align = s.m.i32(4);
                let y = if mode == "none" {
                    x
                } else {
                    let r = s.op(
                        a,
                        "rawBufferLoad.f32",
                        Attr::ReadOnly,
                        s.t.res_ret,
                        139,
                        &[h, at, undef, mask, align],
                    );
                    let v = s.m.extract(a, r, 0);
                    s.m.cast(a, Cast::Bitcast, v, s.t.i32)
                };
                s.m.terminate(a, Term::Br(j));
                s.m.terminate(b, Term::Br(j));
                let phi = s.m.phi(j, s.t.i32);
                s.m.set_phi(phi, vec![(y, a), (if mode == "phi" { prev } else { z }, b)]);
                if step == 0 {
                    match mode {
                        "store" => {
                            s.m.store(j, p, phi);
                        }
                        "barrier" => {
                            s.op(j, "barrier", Attr::NoDuplicate, s.t.void, 80, &[x]);
                        }
                        "wave" => {
                            s.op(
                                j,
                                "waveReadLaneFirst.i32",
                                Attr::NoUnwind,
                                s.t.i32,
                                118,
                                &[x],
                            );
                        }
                        _ => {}
                    }
                } else {
                    s.m.store(j, p, prev);
                    s.m.store(j, p, phi);
                }
                prev = phi;
                head = j;
            }
            s.m.terminate(head, Term::Ret);
            assert_eq!(s.m.fuse_guarded_reads(), mode == "ok", "{mode}");
            if mode == "ok" {
                assert_eq!(s.m.blocks[head].phis.len(), 2);
                for &i in &s.m.blocks[head].phis {
                    let Op::Phi(edges) = &s.m.insts[i as usize].op else {
                        panic!()
                    };
                    assert_eq!(edges[0].1, first);
                }
                s.m.merge(LOADS | REUSE | FIXED, s.m.opt_config_of(crate::emit::by_hash::OptProfile::Standard));
                s.m.drop_dead();
                assert_eq!(
                    s.m.blocks[first]
                        .body
                        .iter()
                        .filter(|&&i| s.m.raw_srv_load(i).is_some())
                        .count(),
                    1
                );
            }
        }
    }
}

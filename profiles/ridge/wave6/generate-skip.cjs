// Pin both Wave6 modules. This is a reproducible transformation of their
// existing SSA, not a pattern match for arbitrary programs or hardware.
const assert = require('node:assert/strict')
const fs = require('node:fs')
const cp = require('node:child_process')
const { createHash } = require('node:crypto')
const { dxc, work, assembler, validator } = require('../tools/context.cjs')
const sha = bytes => createHash('sha256').update(bytes).digest('hex')
const dump = file => cp.execFileSync(dxc, ['-dumpbin', file], { encoding: 'utf8', maxBuffer: 24e6 }).replaceAll('\r', '')
const profiles = [
  {
    id: 'be6ce5d849d51127',
    input: '094cec8ab913b4378f3320d0705b76b530787ef2ea9b5ccc8dd485a452a8bfc2',
    output: '607a5b7c65e6ea6c2cc8d324735db5f91833e45ce3b11ad3cd0dac117a38c8fd',
    first: 7157, ballot: 11891, last: 12327, outputs: 53,
    second: [12527, 13964, 19516], end: 24847, sources: [12319, 13950, 19503]
  },
  {
    id: '922e1d0ee1e19a85',
    input: 'bec85e7a548ec67d7d0436d63a30ede2dfe8b6b071ae5a08d951bb38edd127d7',
    output: '790e9ba16f6110d45c9761ef77f36e04b255890a3254f5776b316b7bac5e45c3',
    first: 8277, ballot: 14090, last: 14530, outputs: 57,
    second: [14730, 16175, 22379], end: 28303, sources: [14524, 16161, 22366]
  }
]
const reg = n => '%' + n
function parse(text) {
  const ops = [], defs = {}, blocks = { '%0': [] }
  let block = '%0'
  for (const line of text.split('\n')) {
    if (line.startsWith('; <label>:')) {
      block = reg(line.split(':')[1].split(' ')[0])
      blocks[block] = []
      continue
    }
    if (!line.startsWith('  ')) continue
    const [, id, t] = line.split(';')[0].trim().match(/^(?:(%\w+) = )?(.*)/)
    const refs = t.replace(/%dx\.types\.\w+/g, '').match(/%\w+/g) || []
    const op = t.split(' ')[0], dx = t.match(/@dx\.op\.(\w+)/)?.[1]
    const row = { line, id, t, op, dx, block, refs, index: ops.length, uses: [] }
    ops.push(row)
    blocks[block].push(row)
    if (id) defs[id] = row
  }
  for (const o of ops) {
    o.args = o.refs.filter(x => defs[x])
    for (const x of o.args) defs[x].uses.push(o)
  }
  return { ops, defs, blocks, at: n => defs[reg(n)] }
}

// A per-wave "any" is written to one slot per physical wave. Only its
// reduction over all four slots can guard a region containing group barriers.
function groupVote({ at, ops, defs }, gate, slot) {
  const g = ops.slice(at(gate - 9).index, at(gate).index + 1)
  assert.deepEqual(g.map(o => o.dx || o.op),
    ['waveAnyTrue', 'zext', 'store', 'barrier', 'load', 'load', 'or', 'load', 'or', 'load', 'or', 'icmp'])
  const vote = at(gate - 10)
  assert.equal(vote.t, 'xor i1 ' + reg(gate - 11) + ', true')
  assert.equal(g[0].args[0], vote.id)
  assert.equal(g[1].t, 'zext i1 ' + g[0].id + ' to i32')
  assert.equal(g[2].args[0], g[1].id)
  assert.equal(g[2].args[1], slot === 5 ? '%52' : '%slot52bank1')
  assert.equal(g[3].t, 'call void @dx.op.barrier(i32 80, i32 9)')
  const indices = g.filter(o => o.op === 'load').map(o => {
    const v = defs[o.args[0]].t.split('i32 ').at(-1)
    if (!v.startsWith('%')) return Number(v)
    const [, a, b] = defs[v].t.match(/^add i32 (\d+), (\d+)$/)
    return Number(a) + Number(b)
  })
  assert.deepEqual(indices, [slot, slot + 1, slot + 2, slot + 3])
  for (const k of [6, 8, 10]) assert.equal(g[k].t, 'or i32 ' + g[k-2].id + ', ' + g[k-1].id)
  assert.equal(g[11].t, 'icmp ne i32 ' + g[10].id + ', 0')
  return { [reg(gate)]: 'false', [vote.id]: 'false', [reg(gate - 11)]: 'true' }
}

// Keep unknown values symbolic. Bitcasts preserve the exact 32 bits. No FP
// rewrites are used. The first region also discards provably unreachable
// predecessors. Its only loop is skipped once its entry ballot is empty.
function resolve({ ops, defs, blocks, at }, start, last, assumptions, trackEdges) {
  const aliases = { ...assumptions }
  const get = x => aliases[x] ?? x
  const known = x => x === 'true' || x === 'false'
  const edges = new Set(), reached = new Set([at(start).block])
  const region = ops.slice(at(start).index, at(last).index + 1)
  const outputs = region.filter(o => o.id && o.uses.some(u => u.index > at(last).index))
  for (const { id, t, op, dx, refs, args, block, index } of region) {
    // All skipped stores target private wave-exchange LDS. Its subsequent
    // consumers start with fresh data in a disjoint slot bank.
    assert(!/atomic|store|discard|ray/i.test(dx || '') && op !== 'atomicrmw')
    if (op === 'store') assert(t.includes('addrspace(3)*'))
    if (trackEdges && !reached.has(block)) continue
    if (op === 'br') {
      const [c, a, b] = refs
      const next = !a ? [c] : !known(get(c)) ? [a, b] : [get(c) === 'true' ? a : b]
      for (const z of next) {
        edges.add(block + '>' + z)
        reached.add(z)
      }
      continue
    }
    if (!id) continue
    let value
    const bool = t.match(/^(and|or|xor) i1 (\S+), (\S+)$/)
    if (op === 'select') {
      const [, c, a, b] = t.match(/^select i1 (%\w+), \w+ (\S+), \w+ (\S+)$/).map(get)
      if (c === 'true' || a === b) value = a
      else if (c === 'false') value = b
      else if (a === 'true' && b === 'false') value = c
    } else if (op === 'phi') {
      const src = [...t.matchAll(/\[ (\S+), (%\w+) \]/g)]
      assert.equal(src.length, t.match(/\[/g).length)
      const choices = src.filter(m => !trackEdges || edges.has(m[2] + '>' + block) ||
        blocks[m[2]].at(-1).index >= index).map(m => get(m[1]))
      if (choices.length && choices.every(x => x === choices[0])) value = choices[0]
    } else if (bool) {
      const [, kind, a, b] = bool.map(get)
      if (kind === 'or') {
        if (a === 'true' || b === 'true') value = 'true'
        else if (a === 'false') value = b
        else if (b === 'false' || a === b) value = a
      } else if (kind === 'and') {
        if (a === 'false' || b === 'false') value = 'false'
        else if (a === 'true') value = b
        else if (b === 'true' || a === b) value = a
      } else {
        if (a === b) value = 'false'
        else if (a === 'false') value = b
        else if (b === 'false') value = a
        else if (known(a) && known(b)) value = 'true'
      }
    } else if (trackEdges && dx === 'waveAnyTrue' && known(get(args[0]))) {
      value = get(args[0])
    } else if (/^bitcast (?:i32|float) %\w+ to (?:float|i32)$/.test(t)) {
      value = get(args[0])
    }
    if (value !== undefined) aliases[id] = value
  }
  const next = ops.slice(at(last).index + 1).find(o => o.op === 'store' || o.op === 'load')
  assert.equal(next.op, 'store')
  assert.equal(next.args[1], '%32')
  return { outputs, get }
}

function secondPixel(text, graph, spec) {
  const { at } = graph
  const types = ['float', 'i32', 'float', 'i32', 'float', 'float']
  const values = [], end = at(spec.end)
  let joined
  for (const [i, f] of spec.second.entries()) {
    const test = at(f), next = 'full' + f
    const facts = groupVote(graph, f, i === 1 ? 5 : 21)
    const { outputs, get } = resolve(graph, f + 1, spec.end, facts, false)
    const source = reg(spec.sources[i])
    assert.deepEqual(outputs.map(o => get(o.id)), ['%221', '%221', '%225', '%225', '%335', source])
    if (joined) assert.deepEqual(joined.map(o => o.id), outputs.map(o => o.id))
    joined = outputs
    let pre = i === 0 ? '  %toBits = bitcast float %221 to i32\n  %toFloat = bitcast i32 %225 to float\n' : ''
    if (i < 2) pre += '  %raw' + f + ' = bitcast i32 ' + source + ' to float\n'
    const out = ['%221', '%toBits', '%toFloat', '%225', '%335', i < 2 ? '%raw' + f : source]
    values.push(out.map(x => '[ ' + x + ', ' + test.block + ' ]'))
    text = text.replaceAll(', ' + test.block + ' ]', ', %' + next + ' ]')
      .replace(test.line + '\n', test.line + '\n' + pre + '  br i1 ' + test.id +
        ', label %' + next + ', label %shortcut\n\n' + next + ':\n')
  }
  let [head, tail] = text.split(end.line + '\n')
  assert(tail)
  const phi = joined.map(({ id }, i) => {
    tail = tail.replace(new RegExp(id + '\\b', 'g'), '%emit' + i)
    const incoming = ['[ ' + id + ', ' + end.block + ' ]', ...values.map(v => v[i])]
    return '  %emit' + i + ' = phi ' + types[i] + ' ' + incoming.join(', ')
  })
  tail = tail.replaceAll(', ' + end.block + ' ]', ', %shortcut ]')
  return head + end.line + '\n  br label %shortcut\n\nshortcut:\n' + phi.join('\n') + '\n' + tail
}

function firstPixel(text, graph, spec) {
  const { at, ops, defs } = graph
  const { first: f, ballot, last } = spec
  const facts = groupVote(graph, f, f === 7157 ? 5 : 21)
  const [a, b] = at(f - 11).args
  // %215 is exactly !%198. The two nested selects for the execution mask
  // therefore give the same condition as the lane test used for this vote.
  assert.equal(at(197).t, 'xor i1 %189, true')
  assert.equal(at(198).t, 'select i1 %196, i1 %197, i1 true')
  assert.equal(at(215).t, 'and i1 %196, %189')
  assert.equal(at(f-11).t, 'or i1 ' + a + ', ' + b)
  const mask = at(f+4).args[1], inner = defs[b].args[0]
  assert.equal(defs[b].t, 'or i1 ' + inner + ', %198')
  assert.equal(defs[mask].t, 'select i1 ' + inner + ', i1 false, i1 %215')
  assert.equal(at(f+4).t, 'select i1 ' + a + ', i1 false, i1 ' + mask)
  assert.equal(at(f+5).t, 'and i1 ' + reg(f+4) + ', ' + reg(f-10))
  assert.equal(at(f+1).t, 'xor i1 ' + reg(f) + ', true')
  assert(at(f+2).t.startsWith('or i1 ' + reg(f+1) + ', '))
  assert.equal(at(f+3).t, 'xor i1 ' + reg(f+2) + ', true')
  for (let k = 1; k <= 5; k++) facts[reg(f+k)] = k <= 2 ? 'true' : 'false'
  if (f === 7157) {
    assert.equal(at(5329).t, 'bitcast float %5328 to i32')
    facts['%5329'] = '%5328'
  }

  // Empty ballot on both physical halves implies that the sum of their
  // CountBits is zero, so the loop gated by that sum is unreachable.
  const propagate = () => resolve(graph, f+6, last, facts, true)
  assert.equal(propagate().get(reg(ballot)), 'false')
  const seq = ops.slice(at(ballot+1).index, at(ballot+8).index+1)
  assert.deepEqual(seq.map(o => o.dx || o.op),
    ['waveActiveBallot', 'extractvalue', 'store', 'barrier', 'load', 'load', 'unaryBits', 'unaryBits', 'add', 'icmp'])
  assert.equal(seq[0].args[0], reg(ballot))
  assert.equal(seq[1].t, 'extractvalue %dx.types.fouri32 ' + seq[0].id + ', 0')
  assert.deepEqual(seq[2].args, [seq[1].id, '%slot32bank1'])
  assert.deepEqual([seq[4].args[0], seq[5].args[0]], ['%slot34bank1', '%slot35bank1'])
  for (const k of [6,7]) assert(seq[k].t.includes('i32 31, i32 ' + seq[k-2].id + ')'))
  assert.equal(seq[8].t, 'add i32 ' + seq[6].id + ', ' + seq[7].id)
  assert.equal(seq[9].t, 'icmp ne i32 ' + seq[8].id + ', 0')
  facts[seq[9].id] = 'false'

  const { outputs, get } = propagate()
  assert.equal(outputs.length, spec.outputs)
  const type = id => {
    const { op, t } = defs[id]
    if (op === 'select') return t.match(/, (\w+) /)[1]
    if (op === 'bitcast') return t.split(' ').at(-1)
    if (op === 'phi') return t.split(' ')[1]
    throw Error(t)
  }
  const casts = [], phi = [], end = at(last), test = at(f+5)
  let [head, tail] = text.split(end.line + '\n')
  assert(tail)
  for (const { id } of outputs) {
    const source = get(id), suffix = id.slice(1)
    assert(defs[source].index < at(f+6).index)
    let value = source
    if (type(id) !== type(source)) {
      value = '%bits' + suffix
      casts.push('  ' + value + ' = bitcast ' + type(source) + ' ' + source + ' to ' + type(id))
    }
    phi.push('  %early' + suffix + ' = phi ' + type(id) + ' [ ' + id + ', ' + end.block +
      ' ], [ ' + value + ', ' + test.block + ' ]')
    tail = tail.replace(new RegExp(id + '\\b', 'g'), '%early' + suffix)
  }
  head = head.replaceAll(', ' + test.block + ' ]', ', %computeSecond ]')
    .replace(test.line + '\n', test.line + '\n' + casts.join('\n') + '\n  br i1 ' + reg(f) +
      ', label %computeSecond, label %skipSecond\n\ncomputeSecond:\n')
  tail = tail.replaceAll(', ' + end.block + ' ]', ', %skipSecond ]')
  return head + end.line + '\n  br label %skipSecond\n\nskipSecond:\n' + phi.join('\n') + '\n' + tail
}

const normalize = text => text.split('define void @main() {')[1].split('\n}')[0].split('\n')
  .map(l => l.trim().split('  ;')[0].trim()).filter(l => l && !l.startsWith(';')).join('\n')
process.chdir(work)
console.log('Build directory', work)
for (const spec of profiles) {
  const path = __dirname + '/' + spec.id
  const file = path + '.opt.dxil', out = spec.id + '.skip'
  assert.equal(sha(fs.readFileSync(file)), spec.input)
  const text = dump(file)
  assert(text.includes('WaveSize=32') && text.includes('NumThreads=(128,1,1)'))
  const graph = parse(text)
  const optimized = firstPixel(secondPixel(text, graph, spec), graph, spec)
  fs.writeFileSync(out + '.ll', optimized)
  cp.execFileSync(assembler, [out + '.ll', out + '.dxil'])
  cp.execFileSync(validator, [out + '.dxil', out + '.checked'])
  const bytes = fs.readFileSync(out + '.dxil')
  assert(bytes.equals(fs.readFileSync(out + '.checked')))
  assert(normalize(optimized) === normalize(dump(out + '.dxil')))
  assert.equal(sha(bytes), spec.output)
  assert(bytes.equals(fs.readFileSync(path + '.skip.dxil')))
  console.log(spec.id, 'four group exits, exact rebuild', spec.output)
}

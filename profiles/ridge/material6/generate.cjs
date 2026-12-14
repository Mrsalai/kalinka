// Narrow specialization for the two complete cbvvis close programs.
// Input digests pin the descriptor layout and the two uses of each condition.
// Bit 0 means the 32-bit word at material +68 is nonzero (df4b only).
// Variant 124 specializes only +124 == 0. No condition on +68.
// Bit 1 means the 32-bit word at material +124 is nonzero.
const assert = require('node:assert/strict')
const crypto = require('node:crypto')
const fs = require('node:fs')
const os = require('node:os')
const path = require('node:path')
const {execFileSync} = require('node:child_process')

const profiles = [
  {
    id: 'df4b2c7798c14c90',
    sha: 'BC7470EEA7559E54696B65B4F38AF3299766E0DE0130DD901E2F5BC50F8E6D45',
    gates: [
      {condition: '%2457', value: '%2453', bit: 1},
      {condition: '%2685', value: '%2684', bit: 2},
    ],
    measured: {
      124: '40878E5FC8CB3063CC01A12FCE96A06539ABEB9751F50AC88A9476C76FA561C4',
      0: '9D87FDBEABB5AAD974B949CF35D513B50D4573F26651455DB8A994043D4EE546',
      1: '4E0B70E2F4923BD81D6DD143AC06FA9FA806710FF717514F479CE5323E7EFF9E',
      2: 'A1FAB7AAD9DEEBB141E67D32318E40557F89EDC499D397943831584FF163C653',
      3: '909D65A3F7526E0AE9F841A8F74ED7400D2A45EC6A2E686FF30BED814FC2E6D3',
    },
  },
  {
    id: 'a6a6702e5c2a8ba9',
    sha: '118E2FCB173705F264F27836B880EF13F4E7B136CC474AA867F36222DF3ED488',
    gates: [{condition: '%2330', value: '%2324', bit: 2}],
    measured: {
      0: '1E4BEBAFAF42C07E72EA0E3CC9A9238F1EA70DC6C8AE6EB40838702CEA93AE93',
      2: '504917BB63EADDA1735279942FDB0FAAF4127DA364D0A6A3C73C375B628222CD',
    },
  },
]
const dxc = process.env.DXC || 'C:/Program Files (x86)/Windows Kits/10/bin/10.0.26100.0/x64/dxc.exe'
const assembler = process.env.DXIL_ASSEMBLER || path.resolve(__dirname, '../../../target/ridge-tools/dxil.exe')
const validator = process.env.DXIL_VALIDATOR || assembler
const work = fs.mkdtempSync(path.join(process.env.MATERIAL6_WORK || os.tmpdir(), 'material6-'))
const run = (exe, args) => execFileSync(exe, args, {
  encoding:'utf8', env:{...process.env, DXC:dxc}, maxBuffer:24e6,
}).replace(/\r/g, '')
const hash = data => crypto.createHash('sha256').update(data).digest('hex').toUpperCase()

function parse(text) {
  const match = text.match(/define void @main\(\) \{\n([\s\S]*?)\n\}/)
  assert(match)
  const blocks = new Map()
  let lines
  for (const raw of ['; <label>:0', ...match[1].split('\n')]) {
    const label = raw.match(/^(?:; <label>:(\d+)|([\w.]+):)/)
    if (label) {
      const key = '%' + (label[1] || label[2])
      assert(!blocks.has(key))
      lines = []
      blocks.set(key, lines)
      continue
    }
    const op = raw.split(';')[0].trim()
    if (op) lines.push(op)
  }
  for (const lines of blocks.values()) {
    assert.match(lines.at(-1), /^(?:br |ret void$)/)
  }
  return {body:match[1], blocks}
}

// Keep the original SSA instructions and order. The only modified operations
// are the known edges and the phi arms of predecessors made unreachable.
function specialize(text, gates, flags) {
  const {body, blocks} = parse(text)
  const selected = new Map()
  for (const {condition, value, bit} of gates) {
    assert(body.includes('  '+condition+' = icmp eq i32 '+value+', 0\n'))
    let seen = 0
    for (const [label, lines] of blocks) {
      const m = lines.at(-1).match(/^br i1 (%\w+), label (%[\w.]+), label (%[\w.]+)$/)
      if (!m || m[1] !== condition) continue
      selected.set(label, flags & bit ? m[3] : m[2])
      seen++
    }
    assert.equal(seen, 2)
  }
  const live = new Set()
  const incoming = new Map()
  const pending = ['%0']
  while (pending.length) {
    const key = pending.pop()
    if (live.has(key)) continue
    live.add(key)
    const block = blocks.get(key)
    if (selected.has(key)) block[block.length-1] = 'br label '+selected.get(key)
    for (const [,dest] of block.at(-1).matchAll(/label (%[\w.]+)/g)) {
      if (!incoming.has(dest)) incoming.set(dest, new Set())
      incoming.get(dest).add(key)
      pending.push(dest)
    }
  }
  for (const label of selected.keys()) assert(live.has(label))
  const ids = new Map()
  const result = []
  function assign(name) {
    assert(!ids.has(name))
    ids.set(name, '%'+ids.size)
  }
  for (const [key, lines] of blocks) {
    if (!live.has(key)) continue
    assign(key)
    if (key !== '%0') result.push('; <label>:'+ids.get(key).slice(1))
    for (let op of lines) {
      const dst = op.match(/^(%\d+) = /)
      if (dst) assign(dst[1])
      if (op.includes(' = phi ')) {
        const kept = [...op.matchAll(/\[ [^[\]]+?, (%[\w.]+) \]/g)]
          .filter(m => incoming.get(key).has(m[1]))
        assert.equal(kept.length, incoming.get(key).size)
        op = op.slice(0,op.indexOf('[')) + kept.map(m=>m[0]).join(', ')
      }
      result.push('  '+op)
    }
  }
  const rebuilt = result.join('\n').replace(/%[\w.]+/g, name => {
    if (/^%\d+$/.test(name)) assert(ids.has(name), name)
    return ids.get(name) || name
  })
  return text.replace(body, rebuilt).replace(/^declare .+? (@dx\.op\.[^(]+\().*$/gm,
    (line, call) => rebuilt.includes(call) ? line : '')
}

const verified = new Map()
for (const {id,sha,gates,measured} of profiles) {
  const src = path.resolve(__dirname, '../mesh6special/'+id+'.cbvvis.dxil')
  assert.equal(hash(fs.readFileSync(src)), sha, 'Unexpected close input '+id)
  const text = run(dxc, ['-dumpbin',src])
  for (const [bits, expected] of Object.entries(measured)) {
    const name = id+'.'+bits
    const base = path.join(work,name)
    const changed = bits === '124'
      ? specialize(text, gates.filter(g=>g.bit===2), 0)
      : specialize(text, gates, Number(bits))
    fs.writeFileSync(base+'.ll',changed)
    run(assembler,[base+'.ll',base+'.dxil'])
    run(validator,[base+'.dxil',base+'.check'])
    const data = fs.readFileSync(base+'.dxil')
    assert.deepEqual(data,fs.readFileSync(base+'.check'))
    assert.equal(hash(data),expected,'Unexpected output '+name)
    const dumped = run(dxc,['-dumpbin',base+'.dxil'])
    assert.deepEqual(parse(dumped).blocks,parse(changed).blocks)
    verified.set(path.resolve(__dirname,name+'.dxil'),data)
    console.log(name, data.length, hash(data))
  }
}
for (const [file, data] of verified) {
  if (process.argv.includes('--write')) fs.writeFileSync(file,data)
  else assert.deepEqual(fs.readFileSync(file),data)
}
console.log('Verified',verified.size,'material variants')

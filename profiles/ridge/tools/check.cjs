// Run from a Visual Studio x64 developer prompt. No game installation required.
const fs = require('node:fs')
const path = require('node:path')
const {execFileSync} = require('node:child_process')
const assert = require('node:assert/strict')
const root = path.resolve(__dirname, '../../..')
const out = path.join(root, 'target/ridge-tools')
const bench = process.argv.includes('--bench')
const run = (exe, args, cwd=out) => execFileSync(exe, args, {cwd, stdio:'inherit'})
const src = file => path.join(__dirname, file)
const exe = name => path.join(out, name + '.exe')
const cpp = name => run('cl', ['/nologo','/std:c++20','/EHsc','/O2','/D_CRT_SECURE_NO_WARNINGS',
    src(name+'.cpp'), '/Fo:'+name+'.obj', '/Fe:'+name+'.exe','d3d12.lib','dxgi.lib'])
const rust = (name, test=false) => {
    const file = exe(test ? name+'-test' : name)
    run('rustc', ['--edition','2024','-O',...(test?['--test']:[]),src(name+'.rs'),'-o',file])
    run(file, [])
}
function verify(script, gpu) {
    const file = src(script+'.cjs')
    const result = execFileSync(process.execPath,[file,...(bench&&gpu?['--bench']:[])],{encoding:'utf8',cwd:root})
    process.stdout.write(result)
    if (!gpu || !bench) return
    const work = result.match(/^Build directory (.+)$/m)[1]
    cpp(gpu)
    if (gpu==='compute') {
        run(exe(gpu), [], work)
        const rows = fs.readFileSync(path.join(work,'pairs.csv'),'utf8').trim().split(/\r?\n/).slice(1)
        assert.equal(rows.length,63*3*50)
        assert.equal(new Set(rows.map(l=>l.split(',')[0])).size,63)
    } else {
        for (const n of ['1','8','99']) {
            const data = execFileSync(exe(gpu), [n], {cwd:work,encoding:'utf8'})
            assert.equal(data.trim().split(/\r?\n/).length-1,10*3*72*4)
            assert.equal(new Set(data.trim().split(/\r?\n/).slice(1).map(l=>l.split(',')[0])).size,10)
            fs.writeFileSync(path.join(work,'mesh-'+n+'.csv'),data)
        }
    }
}

fs.mkdirSync(out,{recursive:true})
cpp('dxil')
verify('pixel4')
verify('dual')
verify('mesh','mesh')
verify('mesh4')
verify('mesh5')
verify('mesh6')
verify('compute4')
verify('compute5')
verify('../compute2/generate','compute')

// Reuse read_late from the production code with a mock reader and a real condition variable.
const texture = fs.readFileSync(path.join(root,'crates/larp-gpu/src/texevents.rs'),'utf8')
const begin = texture.indexOf('fn read_late(')
const end = texture.indexOf('fn read_claimed(',begin)
assert(begin>=0 && end>begin)
process.env.RIDGE_BENCH = out
fs.writeFileSync(path.join(out,'claim.rs'),texture.slice(begin,end))
rust('texture',true)
if (bench) {
    for(const name of ['texture','gather','cost']) rust(name)
}

// All generated files belong to the build tree. Never rewrite a production profile.
const fs = require('node:fs')
const path = require('node:path')
const root = path.resolve(__dirname, '..') + '/'
const out = path.resolve(root, '../../target/ridge-tools')
fs.mkdirSync(out, { recursive: true })
const work = fs.mkdtempSync(path.join(out, 'run-')) + '/'
const dxc = path.resolve(process.env.DXC || 'C:/Program Files (x86)/Windows Kits/10/bin/10.0.26100.0/x64/dxc.exe')
const tool = path.join(out, 'dxil.exe')
const assembler = path.resolve(process.env.DXIL_ASSEMBLER || tool)
const validator = path.resolve(process.env.DXIL_VALIDATOR || tool)
process.env.DXC = dxc
module.exports = { root, work, dxc, assembler, validator }

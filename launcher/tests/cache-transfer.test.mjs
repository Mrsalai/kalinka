import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import test from 'node:test'
import { setImmediate as tick } from 'node:timers/promises'
import { Script } from 'node:vm'
import ts from 'typescript'

const src = ts.createSourceFile('main.ts', readFileSync(new URL('../src/main.ts', import.meta.url), 'utf8'), ts.ScriptTarget.Latest)
const names = ['isBusyProcess', 'updateLocksClose', 'transferChoice', 'transferAvailable', 'transferCache']
const handlers = src.statements.filter(node => ts.isFunctionDeclaration(node) && names.includes(node.name?.text))
assert.equal(handlers.length, names.length)
const script = new Script(ts.transpileModule(handlers.map(node => node.getText(src)).join('\n'), {
  compilerOptions: { target: ts.ScriptTarget.ES2022, module: ts.ModuleKind.None },
}).outputText, { filename: 'main.ts:cache-transfer' })

function fixture() {
  const actions = {
    set innerHTML(html) { state.buttons = [...html.matchAll(/<button/g)].map(() => ({ focus() {} })) },
    querySelectorAll() { return state.buttons },
  }
  const detail = { setAttribute() {}, append(text) { this.note = text } }
  const dialog = {
    setAttribute() {}, focus() {}, remove() {}, showModal() { this.open = true }, close() { this.open = false },
    querySelector(key) { return key === '.version-actions' ? actions : detail },
  }
  const state = {
    transferringCache: false, starting: false, stopping: false, process: undefined, runtimeBusy: false,
    modsBusy: false, setupBusy: null, updateInstalling: false, updateRevision: 0, cacheEdit: undefined,
    config: { paths: { cacheDir: 'D:/Cache' } }, pathStates: {}, pathsReady: () => true,
    async flushPendingWrites() {}, updateChrome() {}, t: String, tx: String, esc: String,
    getLanguage: () => 'en', formatBytes: String, setNotice: error => { state.error = error },
    document: { createElement: () => dialog }, app: { append() {} }, dialog, detail,
    path: 'D:/Shared/кэш.zip', pickers: [], calls: [],
    open(options) { state.pickers.push({ type: 'open', options }); return state.path },
    save(options) { state.pickers.push({ type: 'save', options }); return state.path },
    report: Promise.withResolvers(),
    invoke(command, args) { state.calls.push({ command, args }); return state.report.promise },
    launchProcess(kind) { state.launch = kind; state.busyAtLaunch = state.isBusyProcess() },
    refreshCacheStatus() { state.refreshed = true },
  }
  script.runInNewContext(state)
  return state
}

test('a running game, an update or an unsuccessful cache edit blocks transfer before file selection', async () => {
  for (const guard of [{ process: { active: true } }, { updateInstalling: true }, { cacheEdit: { saved: Promise.resolve(false) } }]) {
    const s = Object.assign(fixture(), guard)
    await s.transferCache('import')
    assert.equal(s.pickers.length, 0)
    assert.equal(s.transferringCache, false)
    assert.equal(s.error, undefined)
  }
})

test('a cancelled import or a changed destination never reaches the core', async () => {
  for (const cancel of ['picker', 'confirmation', 'cacheDir']) {
    const s = fixture()
    if (cancel === 'picker') s.path = null
    const pending = s.transferCache('import')
    await tick()
    assert.equal(s.pickers[0].type, 'open')
    if (cancel === 'cacheDir') {
      s.config.paths.cacheDir = 'E:/Cache'
      s.buttons[1].onclick()
    } else if (cancel === 'confirmation') s.buttons[0].onclick()
    await pending
    assert.equal(s.calls.length, 0)
    assert.equal(s.transferringCache, false)
    assert.equal(s.error, undefined)
  }
})

test('import locks competing actions through the merge and only warms on request', async () => {
  for (const warm of [false, true]) {
    const s = fixture()
    const pending = s.transferCache('import')
    await tick()
    assert.equal(s.calls.length, 0)
    assert.match(s.dialog.innerHTML, /trusted ZIP/)
    s.buttons[1].onclick()
    await tick()
    assert.equal(s.calls[0].command, 'transfer_cache')
    assert.equal(s.calls[0].args.action, 'import')
    assert.equal(s.calls[0].args.config, s.config)
    assert.equal(s.calls[0].args.path, s.path)
    assert.equal(s.updateLocksClose(), true)
    let prevented = false
    s.dialog.oncancel({ preventDefault() { prevented = true } })
    await s.transferCache('export')
    assert.equal(prevented, true)
    assert.equal(s.pickers.length, 1)
    assert.equal(s.isBusyProcess(), true)
    s.report.resolve({ shaders: 4, pipelines: 1234, quads: 5, bytes: 99 })
    await tick()
    assert.match(s.detail.innerHTML, /1,234/)
    assert.match(s.detail.note, /GPU/)
    assert.equal(s.launch, undefined)
    s.buttons[Number(warm)].onclick()
    await pending
    assert.equal(s.updateLocksClose(), false)
    assert.equal(s.launch, warm ? 'warm' : undefined)
    if (warm) assert.equal(s.busyAtLaunch, false)
    else assert.equal(s.refreshed, true)
  }
})

test('export suggests a timestamped ZIP and releases the UI after a failed write', async () => {
  const s = fixture()
  const pending = s.transferCache('export')
  await tick()
  assert.equal(s.pickers[0].type, 'save')
  assert.match(s.pickers[0].options.defaultPath, /^vodka-cache-\d{8}-\d{6}\.zip$/)
  assert.match(s.dialog.innerHTML, /shader bytecode/)
  s.buttons[1].onclick()
  await tick()
  assert.equal(s.calls[0].args.action, 'export')
  s.report.reject('This ZIP already exists. Choose a new file name.')
  await pending
  assert.match(s.error, /already exists/)
  assert.equal(s.dialog.open, false)
  assert.equal(s.transferAvailable(), true)
  assert.equal(s.launch, undefined)
})

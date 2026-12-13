import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import test from 'node:test'
import { setImmediate as tick } from 'node:timers/promises'
import { Script } from 'node:vm'
import ts from 'typescript'
import { ShaderStats } from '../src/shaderStats.ts'

// Drive the real status and switch handlers without starting a native process.
const main = ts.createSourceFile('main.ts', readFileSync(new URL('../src/main.ts', import.meta.url), 'utf8'), ts.ScriptTarget.Latest)
const names = ['wireEvents', 'resetLiveMetrics', 'updateShaderDrawer', 'handleProcessStatus',
  'launchProcess', 'matchesPreparation', 'stopProcess', 'isBusyProcess', 'changePath']
const handlers = main.statements.filter(node => ts.isFunctionDeclaration(node) && names.includes(node.name?.text))
const script = new Script(ts.transpileModule(handlers.map(node => node.getText(main)).join('\n'), {
  compilerOptions: { target: ts.ScriptTarget.ES2022, module: ts.ModuleKind.None },
}).outputText)

async function fixture() {
  const events = {}, calls = []
  class HTMLInputElement {}
  const toggle = Object.assign(new HTMLInputElement(), { dataset: { afterShaders: 'play' } })
  const state = {
    HTMLInputElement, ShaderStats, calls, toggle, tab: 'Play', process: undefined, playAfterShaders: undefined,
    config: { paths: { gameDir: 'F:/first', larpExe: 'F:/first/vodka.exe' }, launch: { anisotropy: 'default', waterResolve: false } },
    ready: true, starting: false, stopping: false, modsBusy: false, runtimeBusy: false,
    updateInstalling: false, updateRevision: 0, pathStates: {}, cacheEdit: undefined,
    app: { addEventListener(type, handler) { events[type] = handler } },
    document: { addEventListener() {} }, window: { addEventListener() {}, setInterval() {} },
    el: id => ({ 'after-shaders-play': toggle, 'shader-drawer': {} })[id],
    updateChrome() { state.updateShaderDrawer() }, pathsReady: () => state.ready,
    setNotice() {}, refineFailureNotice: () => ({}),
    async savePath(key, value) { state.config.paths[key] = value; return true },
    flushPendingWrites: () => state.writes,
    invoke(command, args) { calls.push([command, args?.kind]) },
    async prepare() {
      await state.launchProcess('shaders')
      assert.deepEqual(calls.pop(), ['start_process', 'shaders'])
      state.status(true)
    },
    status(active, extra) {
      state.handleProcessStatus({ kind: 'shaders', active, message: 'Preparing shaders', ...extra })
    },
    check(checked) { toggle.checked = checked; events.change({ target: toggle }) },
  }
  script.runInNewContext(state)
  state.wireEvents()
  await state.prepare()
  return state
}

test('shader autoplay waits for success and pending saves and can only run once', async () => {
  const s = await fixture()
  assert.equal(s.toggle.checked, false)
  s.check(true)
  s.shaderStats.ingest('PROGRESS 10/10')
  s.status(true, { done: 10, total: 10 })
  assert.equal(s.toggle.checked, true)
  assert.deepEqual(s.calls, [])
  const writes = Promise.withResolvers()
  s.writes = writes.promise
  s.status(false)
  assert.deepEqual(s.calls, [])
  writes.resolve()
  await tick()
  s.status(false)
  await s.prepare()
  assert.equal(s.toggle.checked, false)
  s.shaderStats.ingest('PROGRESS 10/10')
  s.status(false)
  await tick()
  assert.deepEqual(s.calls, [['start_process', 'play']])
})

test('shader autoplay stays off after cancellation, incomplete work or a changed launch target', async () => {
  for (const reason of ['off', 'uncheck', 'cancelled', 'failed', 'stop', 'partial', 'path', 'unready', 'update', 'save']) {
    const s = await fixture()
    if (reason !== 'off') s.check(true)
    if (reason === 'uncheck') s.check(false)
    if (reason === 'stop') void s.stopProcess()
    s.shaderStats.ingest(reason === 'partial' ? 'PROGRESS 9/10' : 'PROGRESS 10/10')
    if (reason === 'path') await s.changePath('gameDir', 'F:/other')
    if (reason === 'unready') s.ready = false
    if (reason === 'update') s.updateInstalling = true
    if (reason === 'save') s.writes = Promise.reject(new Error('save failed'))
    s.status(false, { cancelled: reason === 'cancelled', failed: reason === 'failed' })
    await tick()
    assert.equal(s.playAfterShaders, undefined, reason)
    assert.ok(!s.calls.some(([command]) => command === 'start_process'), reason)
  }
})

test('a late executable change before opt-in or during the final save cancels autoplay', async () => {
  for (const beforeOptIn of [true, false]) {
    const s = await fixture()
    const writes = Promise.withResolvers()
    s.writes = writes.promise
    if (beforeOptIn) s.config.paths.larpExe = 'F:/second/vodka.exe'
    s.check(true)
    s.shaderStats.ingest('PROGRESS 10/10')
    s.status(false)
    if (!beforeOptIn) s.config.paths.larpExe = 'F:/second/vodka.exe'
    writes.resolve()
    await tick()
    assert.deepEqual(s.calls, [])
  }
})

async function changePreparedOption(key, next) {
  for (const timing of ['before opt-in', 'off tab', 'during save']) {
    const s = await fixture()
    const writes = Promise.withResolvers()
    s.writes = writes.promise
    if (timing === 'before opt-in') {
      s.config.launch[key] = next
      s.updateChrome()
      assert.equal(s.toggle.disabled, true)
    }
    s.check(true)
    if (timing === 'off tab') {
      s.tab = 'Settings'
      s.config.launch[key] = next
    }
    s.shaderStats.ingest('PROGRESS 10/10')
    s.status(false)
    assert.equal(s.starting, timing === 'during save', timing)
    if (timing === 'during save') s.config.launch[key] = next
    writes.resolve()
    await tick()
    assert.deepEqual(s.calls, [], timing)

    s.tab = 'Play'
    await s.prepare()
    assert.equal(s.toggle.disabled, false)
    s.check(true)
    s.shaderStats.ingest('PROGRESS 10/10')
    s.status(false)
    await tick()
    assert.deepEqual(s.calls, [['start_process', 'play']], timing)
  }
}

test('shader autoplay requires the same water shader through the final save', () => changePreparedOption('waterResolve', true))
test('shader autoplay requires the same anisotropy through the final save', () => changePreparedOption('anisotropy', '8'))

test('the play-only DLSS-G HUD setting does not invalidate shader preparation', async () => {
  const s = await fixture()
  s.check(true)
  s.config.launch.frameGenerationUi = true
  s.updateChrome()
  assert.equal(s.toggle.checked, true)
  s.shaderStats.ingest('PROGRESS 10/10')
  s.status(false)
  await tick()
  assert.deepEqual(s.calls, [['start_process', 'play']])
})

test('switching folders disables autoplay until a new preparation uses the new folder', async () => {
  const s = await fixture()
  s.tab = 'Settings'
  await s.changePath('gameDir', 'F:/second')
  s.tab = 'Play'
  s.updateChrome()
  assert.equal(s.toggle.disabled, true)
  s.check(true) // even a delayed change event from the previous control cannot arm it
  s.shaderStats.ingest('PROGRESS 8/8')
  s.status(false)
  await tick()
  assert.deepEqual(s.calls, [])

  await s.prepare()
  assert.equal(s.toggle.disabled, false)
  assert.equal(s.toggle.checked, false)
  s.check(true)
  s.shaderStats.ingest('prepared 7/8 shaders (7 cached, 0 newly translated, 0 pipelines, 1 skipped)')
  s.status(false)
  await tick()
  assert.deepEqual(s.calls, [['start_process', 'play']])
})

test('autoplay needs a successful shader, even on a clean exit with completed progress', async () => {
  for (const lines of [
    [],
    ['PROGRESS 0/0', 'prepared 0/0 shaders (no shader containers found)'],
    ['PROGRESS 8/8', 'prepared 0/8 shaders (0 cached, 0 newly translated, 0 pipelines, 8 skipped)'],
    ['programs 0 translated of 8'],
  ]) {
    const s = await fixture()
    s.check(true)
    for (const line of lines) s.shaderStats.ingest(line)
    s.status(false)
    await tick()
    assert.deepEqual(s.calls, [], lines.join(' / '))
  }
})

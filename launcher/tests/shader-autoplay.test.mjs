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
  'launchProcess', 'stopProcess', 'isBusyProcess', 'changePath']
const handlers = main.statements.filter(node => ts.isFunctionDeclaration(node) && names.includes(node.name?.text))
const script = new Script(ts.transpileModule(handlers.map(node => node.getText(main)).join('\n'), {
  compilerOptions: { target: ts.ScriptTarget.ES2022, module: ts.ModuleKind.None },
}).outputText)

function fixture() {
  const events = {}, calls = []
  class HTMLInputElement {}
  const toggle = Object.assign(new HTMLInputElement(), { dataset: { afterShaders: 'play' } })
  const state = {
    HTMLInputElement, ShaderStats, calls, toggle, tab: 'Play', process: undefined, playAfterShaders: undefined,
    config: { paths: { larpExe: 'F:/first/vodka.exe' } },
    ready: true, starting: false, stopping: false, modsBusy: false, runtimeBusy: false,
    updateInstalling: false, updateRevision: 0, pathStates: {}, cacheEdit: undefined,
    app: { addEventListener(type, handler) { events[type] = handler } },
    document: { addEventListener() {} }, window: { addEventListener() {}, setInterval() {} },
    el: id => ({ 'after-shaders-play': toggle, 'shader-drawer': {} })[id],
    updateChrome() { state.updateShaderDrawer() }, pathsReady: () => state.ready,
    setNotice() {}, refineFailureNotice: () => ({}), savePath: async () => true,
    flushPendingWrites: () => state.writes,
    invoke(command, args) { calls.push([command, args?.kind]) },
    status(active, extra) {
      state.handleProcessStatus({ kind: 'shaders', active, message: 'Preparing shaders', ...extra })
    },
    check(checked) { toggle.checked = checked; events.change({ target: toggle }) },
  }
  script.runInNewContext(state)
  state.wireEvents()
  state.status(true)
  return state
}

test('shader autoplay waits for success and pending saves and can only run once', async () => {
  const s = fixture()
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
  s.status(true)
  assert.equal(s.toggle.checked, false)
  s.status(false)
  await tick()
  assert.deepEqual(s.calls, [['start_process', 'play']])
})

test('shader autoplay stays off after cancellation, incomplete work or a changed launch target', async () => {
  for (const reason of ['off', 'uncheck', 'cancelled', 'failed', 'stop', 'partial', 'path', 'unready', 'update', 'save']) {
    const s = fixture()
    if (reason !== 'off') s.check(true)
    if (reason === 'uncheck') s.check(false)
    if (reason === 'stop') void s.stopProcess()
    if (reason === 'partial') s.shaderStats.ingest('PROGRESS 9/10')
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

test('a late executable change cancels an automatic launch before IPC', async () => {
  const s = fixture()
  const writes = Promise.withResolvers()
  s.writes = writes.promise
  s.check(true)
  s.status(false)
  s.config.paths.larpExe = 'F:/second/vodka.exe'
  writes.resolve()
  await tick()
  assert.deepEqual(s.calls, [])
})

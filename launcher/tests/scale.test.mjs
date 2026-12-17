import assert from 'node:assert/strict'
import test from 'node:test'
import { Script } from 'node:vm'
import ts from 'typescript'
import { launcherScript, modules } from './launcher-source.mjs'

const scale = modules.find(file => file.fileName === 'scale.ts')
const source = scale.statements.filter(node => !ts.isImportDeclaration(node) && !ts.isExportDeclaration(node))
const script = new Script(launcherScript(source.map(node => node.getText()).join('\n')), { filename: 'launcher:scale' })

function launcher(localStorage) {
  const zooms = []
  const app = {
    localStorage, zooms,
    getCurrentWindow: () => ({ innerSize: () => ({ width: 1040, height: 700 }), scaleFactor: () => 1 }),
    getCurrentWebview: () => ({ setZoom: zoom => zooms.push(zoom) }),
    renderChoices: (_kind, _key, _label, current) => current,
  }
  script.runInNewContext(app)
  return app
}

function blocked() { throw new Error('Storage unavailable') }

for (const [name, getItem, initial] of [
  ['blocked storage', blocked, 'auto'],
  ['read-only storage', () => '0.9', '0.9'],
]) {
  test(`interface size survives redraws and resets with ${name}`, async () => {
    const storage = { getItem, setItem: blocked }
    const app = launcher(storage)
    assert.equal(app.readUiScale(), initial)
    app.writeUiScale('1.3')
    await app.applyUiScale()
    assert.equal(app.readUiScale(), '1.3')
    assert.equal(app.renderUiScaleControl(), '1.3')
    assert.deepEqual(app.zooms, [1.3])
    assert.equal(launcher(storage).readUiScale(), initial)
    app.writeUiScale('auto')
    await app.applyUiScale()
    assert.equal(app.readUiScale(), 'auto')
    assert.deepEqual(app.zooms, [1.3, 1])
  })
}

test('interface size validates stored preferences and persists the next choice after recovery', async () => {
  const values = new Map([['vodka.uiScale', 'bad']])
  const storage = { getItem: key => values.get(key), setItem: blocked }
  const app = launcher(storage)
  assert.equal(app.readUiScale(), 'auto')
  app.writeUiScale('1.3')
  assert.equal(app.readUiScale(), '1.3')
  storage.setItem = (key, value) => values.set(key, value)
  app.writeUiScale('1.15')
  await app.applyUiScale()
  assert.deepEqual(app.zooms, [1.15])
  assert.equal(values.get('vodka.uiScale'), '1.15')
  assert.equal(launcher(storage).readUiScale(), '1.15')
  values.set('vodka.uiScale', '1')
  assert.equal(app.readUiScale(), '1')
})

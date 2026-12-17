import assert from 'node:assert/strict'
import test from 'node:test'
import { Script } from 'node:vm'
import ts from 'typescript'
import { launcherScript, statements } from './launcher-source.mjs'

const quiet = statements.find(node => ts.isFunctionDeclaration(node) && node.name?.text === 'quietWhilePlaying')
assert.ok(quiet)
const script = new Script(launcherScript(quiet.getText()), { filename: 'launcher:quiet-while-playing' })

function quietWith(process, focused) {
  let quieted
  const state = {
    process,
    document: {
      hasFocus: () => focused,
      documentElement: { classList: { toggle(name, on) { assert.equal(name, 'quiet-while-playing'); quieted = on } } },
    },
  }
  script.runInNewContext(state)
  state.quietWhilePlaying()
  return quieted
}

test('animations pause only while a game runs and the launcher is not focused', () => {
  const playing = { kind: 'play', active: true }
  assert.equal(quietWith(playing, false), true)
  assert.equal(quietWith(playing, true), false)
  assert.equal(quietWith({ kind: 'shaders', active: true }, false), false)
  assert.equal(quietWith({ kind: 'play', active: false }, false), false)
  assert.equal(quietWith(null, false), false)
})

test('process status and the window focus events both update it', () => {
  const main = statements.find(node => ts.isFunctionDeclaration(node) && node.name?.text === 'main').getText()
  assert.match(main, /handleProcessStatus\(status\)\s+quietWhilePlaying\(\)/)
  for (const event of ['blur', 'focus']) {
    assert.ok(main.includes(`window.addEventListener('${event}', quietWhilePlaying)`))
  }
})

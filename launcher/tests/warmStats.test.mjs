import assert from 'node:assert/strict'
import test from 'node:test'
import { parseWarmStats } from '../src/warmStats.ts'

const current = '[5340/138181 | skipped=4417 | compiled=923 | err=0 | 23.1/s | 55.2s | compiled/s=15.2 | skipped/s=7.9 | ETA=5750s]'

test('warm uses the reported rolling rates and ETA, not a lifetime average', () => {
  const expected = {
    throughput: 23.1, compiled: 923, skipped: 4417, compileRate: 15.2, skipRate: 7.9, etaSeconds: 5750,
  }
  assert.deepEqual(parseWarmStats(current), expected)
  assert.deepEqual(parseWarmStats(current.replaceAll(' ', '')), expected)
  assert.deepEqual(parseWarmStats(' ' + current.replaceAll('/', ' / ').replaceAll('=', ' = ') + ' '), expected)
})

test('idle warm reports zero rates and no time estimate until the CLI supplies one', () => {
  const idle = '[0/130 | skipped=0 | compiled=0 | err=0 | 0.0/s | 5.2s | compiled/s=0.0 | skipped/s=0.0 | ETA=--]'
  assert.deepEqual(parseWarmStats(idle), {
    throughput: 0, compiled: 0, skipped: 0, compileRate: 0, skipRate: 0, etaSeconds: null,
  })
  assert.equal(parseWarmStats(current.replace('5750s', '--')).etaSeconds, null)
  assert.equal(parseWarmStats(current.replace('5750s', '0s')).etaSeconds, 0)
})

test('legacy warm uses the overall rate for an estimate and leaves recent rates unavailable', () => {
  const legacy = '[26/130 | skipped=19 | compiled=7 | err=0 | 14.2/s | 1.8s]'
  assert.deepEqual(parseWarmStats(legacy), {
    throughput: 14.2, compiled: 7, skipped: 19, compileRate: null, skipRate: null, etaSeconds: 8,
  })
  assert.equal(parseWarmStats(legacy.replace('14.2/s', '0.0/s')).etaSeconds, null)
})

test('unrelated, incomplete and invalid lines leave the warm detail row hidden', () => {
  for (const message of [
    'Warming cache…', 'PROGRESS 4/12 compiling', '[INFO] compiling', current.slice(0, -1),
    current.replace('23.1', 'NaN'), current.replace('5750s', '-1s'), current.replace('138181', '0'),
    current.replace('4417', '9'.repeat(60)), current.replace('15.2', '9'.repeat(350)),
  ]) assert.equal(parseWarmStats(message), null)
})

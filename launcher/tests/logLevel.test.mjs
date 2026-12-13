import assert from 'node:assert/strict'
import test from 'node:test'
import { logTag } from '../src/logLevel.ts'

const line = (level, source = 'stderr') => ({ source, text: `2026-12-13T07:07:00.341040Z ${level.padStart(5)} vodka: build` })

test('a tracing line is tagged with its own level', () => {
  assert.deepEqual(logTag(line('INFO')), { label: 'INFO', error: false })
  assert.deepEqual(logTag(line('WARN')), { label: 'WARN', error: false })
  assert.deepEqual(logTag(line('ERROR')), { label: 'ERR', error: true })
  const coloured = '\x1b[2m2026-12-13T07:07:00Z\x1b[0m \x1b[32m INFO\x1b[0m vodka: build'
  assert.equal(logTag({ source: 'stderr', text: coloured }).label, 'INFO')
})

test('other lines keep the stream they came from', () => {
  assert.deepEqual(logTag({ source: 'stderr', text: "thread 'main' panicked" }), { label: 'ERR', error: true })
  assert.equal(logTag({ source: 'stdout', text: 'mapped at 0x0' }).label, 'OUT')
  assert.equal(logTag({ source: 'launcher', text: 'Play' }).label, 'SYS')
})

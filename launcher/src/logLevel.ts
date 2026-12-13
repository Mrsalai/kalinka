import type { LogLine } from './types'

// The game writes every tracing line to stderr, so the stream alone says
// nothing about severity: read the level that follows the timestamp.
const tracing = /^(?:\x1b\[[0-9;]*m|\s)*\d{4}-\d\d-\d\dT[\d:.]+Z(?:\x1b\[[0-9;]*m|\s)*(TRACE|DEBUG|INFO|WARN|ERROR)\b/

export function logTag(line: Pick<LogLine, 'source' | 'text'>): { label: string; error: boolean } {
  const level = line.text.match(tracing)?.[1]
  if (level) {
    const label = level === 'ERROR' ? 'ERR' : level === 'DEBUG' ? 'DBG' : level === 'TRACE' ? 'TRC' : level
    return { label, error: level === 'ERROR' }
  }
  if (line.source === 'stdout') return { label: 'OUT', error: false }
  if (line.source === 'stderr') return { label: 'ERR', error: true }
  return { label: 'SYS', error: false }
}

import { invoke } from '@tauri-apps/api/core'
import type { Config, LogLine, ProcessStatus } from '../types'

export interface Crash {
  id: string
  /** Unsigned process status, or null when the OS supplied no exit code. */
  exitCode: number | null
  faultingModule: string | null
  likelyCause: string
  nextSteps: string[]
  confidence: 'likely' | 'unknown'
}

/** Payload of process-status. Only unsuccessful, uncancelled Play exits have a card. */
export interface DiagnosticStatus extends ProcessStatus {
  crash: Crash | null
}

/** process-log emits batches. source remains stdout, stderr or launcher. */
export interface DiagnosticLogLine extends LogLine {
  category: 'launcher' | 'game' | 'shaders'
  level: 'info' | 'warn' | 'error'
}

export function buildDiagnostics(config: Config, linesPerSource = 40): Promise<string> {
  return invoke<string>('build_diagnostics', { config, linesPerSource })
}

/** Call from Copy diagnostics or Copy report. Surface clipboard failures to the user. */
export async function copyDiagnostics(config: Config, linesPerSource = 40): Promise<void> {
  // The browser checks focus when the write is called, so hand over the text later:
  // building the report takes long enough for the player to switch windows.
  const report = buildDiagnostics(config, linesPerSource)
  const item = new ClipboardItem({ 'text/plain': report.then(text => new Blob([text], { type: 'text/plain' })) })
  // A failed build rejects the write with a browser error; show the build's own.
  await navigator.clipboard.write([item]).catch(async error => { await report; throw error })
}

export function reportIssue(): Promise<void> {
  return invoke<void>('open_link', { name: 'report-issue' })
}

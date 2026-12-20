import { invoke } from '@tauri-apps/api/core'
import { listen } from '@tauri-apps/api/event'
import { t } from './i18n'
import { formatDuration, tx } from './render'
import { state } from './state'
import './playtime.css'

interface Stats {
  totalMs: number
  activeMs: number
  lastMs: number
  lastActiveMs: number
}

let stats: Stats | undefined
let running = false
let unavailable = false

function update(): void {
  const text = (id: string, value: string) => {
    const field = document.getElementById(id)
    if (field) field.textContent = value
  }
  text('pt-total', stats ? formatDuration(stats.totalMs) : '—')
  text('pt-active', stats ? formatDuration(stats.activeMs) : '—')
  text('pt-session-label', running ? t('Current session') : t('Last session'))
  text('pt-session', stats ? t('{0} open · {1} active', formatDuration(stats.lastMs), formatDuration(stats.lastActiveMs)) : '—')
  text('pt-status', unavailable ? t('Playtime unavailable') : running ? t('Tracking playtime') : '')
}

export function playtimePanel(): string {
  if (state.config.linux) return ''
  queueMicrotask(update)
  return `<section class="playtime-panel" aria-label="${tx('Playtime')}">
    <div class="pt-heading"><strong>${tx('Playtime')}</strong><small id="pt-status"></small></div>
    <dl>
      <div><dt>${tx('Total time open')}</dt><dd id="pt-total">—</dd></div>
      <div><dt>${tx('Active gameplay (est.)')}</dt><dd id="pt-active">—</dd></div>
      <div><dt id="pt-session-label">${tx('Last session')}</dt><dd id="pt-session">—</dd></div>
    </dl>
  </section>`
}

export async function connectPlaytime(): Promise<void> {
  if (state.config.linux) return
  try {
    let received = false
    await listen<[Stats, boolean]>('playtime', ({ payload: [nextStats, activeSession] }) => {
      received = true
      stats = nextStats
      running = activeSession
      unavailable = false
      update()
    })
    const saved = await invoke<Stats>('playtime_stats')
    if (!received) {
      stats = saved
      update()
    }
  } catch {
    unavailable = true
    update()
  }
}

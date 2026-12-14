import { invoke } from '@tauri-apps/api/core'
import { icons } from '../controls'
import { padAudioRows, type PadAudio } from '../padAudio'
import { el, replaceContent, tx } from '../render'
import { state } from '../state'

let busy = false
let lastCheck = 0
let pads: PadAudio[] | null | undefined
// An Edge can replace a standard controller between scans. Give each model
// its own enumeration window without exposing device IDs to the webview.
let missingSince = new Map<boolean, number>()
let dismissed = ''
// Keep focus and avoid repeating unchanged announcements during polling.
const content = new WeakMap<HTMLElement, string>()

function drawPadAudio(): void {
  const host = el('pad-audio')
  if (!host) return
  const play = state.tab === 'Play'
  const enabled = state.config.launch.dsHaptics
  const warning = padAudioRows(pads ?? null, enabled, true, tx,
    pad => lastCheck - (missingSince.get(pad.edge) ?? lastCheck))
  if (warning !== dismissed) dismissed = ''
  const rows = play ? warning
    : pads === undefined ? tx('Checking…') : padAudioRows(pads, enabled, false, tx)
  host.hidden = !rows || (play && dismissed === warning)
  if (host.hidden) return

  const sound = pads?.some(pad => pad.state !== 'bluetooth')
  const html = `<div class="callout pad-audio-panel">
    <div class="callout-text">${rows}</div>
    <div class="callout-actions">
      ${sound ? `<button id="pad-sound" type="button" class="btn sm" data-action="open-link" data-link="sound-settings">${tx('Sound settings')}</button>` : ''}
      ${play
        ? `<button type="button" class="btn sm ghost" data-action="dismiss-pad-audio">${tx('Dismiss')}</button>`
        : `<button id="pad-recheck" type="button" class="btn sm ghost" data-action="recheck-pad-audio">${icons.refresh}${tx('Recheck')}</button>`}
    </div></div>`
  if (content.get(host) !== html) {
    content.set(host, html)
    replaceContent(host, html)
  }
  host.dataset.warning = warning
}

export function dismissPadAudio(): void {
  dismissed = el('pad-audio')?.dataset.warning ?? ''
  drawPadAudio()
}

export function mountPadAudio(parent: HTMLElement | null): void {
  if (!parent || !state.boot?.platform?.padAudio || el('pad-audio')) return
  const host = document.createElement('div')
  host.id = 'pad-audio'
  host.setAttribute('role', 'status')
  parent.prepend(host)
  drawPadAudio()
  void refreshPadAudio()
}

export async function refreshPadAudio(force = false): Promise<void> {
  if (!state.boot?.platform?.padAudio || !el('pad-audio') || document.hidden || busy) return
  // Use the existing 2.5 s settings timer, skipping every other tick.
  if (!force && Date.now() - lastCheck < 4500) return
  busy = true
  try {
    pads = await invoke<PadAudio[]>('dualsense_audio')
  } catch {
    pads = null
  } finally {
    lastCheck = Date.now()
    const waiting = new Map<boolean, number>()
    for (const pad of pads ?? []) {
      if (pad.state === 'missing') waiting.set(pad.edge, missingSince.get(pad.edge) ?? lastCheck)
    }
    missingSince = waiting
    busy = false
    drawPadAudio()
  }
}

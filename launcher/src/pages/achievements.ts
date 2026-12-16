import {
  getAchievements,
  openAchievementsFolder,
  resetAchievements,
  type AchievementItem,
  type AchievementsOverview,
} from '../api/achievements'
import { backendText } from '../backend-text'
import { icons } from '../controls'
import { setNotice } from '../feedback'
import { getLanguage, t } from '../i18n'
import { isBusyProcess, tx } from '../render'
import { state } from '../state'
import type { AchievementFilter } from '../types'
import { esc } from '../ui'
import { type Page, views } from '../views'
import './achievements.css'

function redrawAchievements(): void {
  views.updateChrome()
  if (state.tab === 'Achievements') views.renderPane()
}

function formatUnlockDate(unixSeconds: number | null): string {
  if (!unixSeconds) return ''
  try {
    return new Intl.DateTimeFormat(getLanguage(), {
      dateStyle: 'medium',
      timeStyle: 'short',
    }).format(new Date(unixSeconds * 1000))
  } catch {
    return new Date(unixSeconds * 1000).toISOString().slice(0, 16).replace('T', ' ')
  }
}

async function refreshAchievements(): Promise<void> {
  const dataDir = state.config?.paths?.dataDir
  if (!dataDir) return
  const request = ++state.achievementsRequest
  state.achievementsLoading = true
  state.achievementsError = undefined
  if (state.tab === 'Achievements') views.renderPane()
  try {
    const overview = await getAchievements(dataDir)
    if (request !== state.achievementsRequest || dataDir !== state.config.paths.dataDir) return
    state.achievementsOverview = overview
  } catch (error) {
    if (request !== state.achievementsRequest) return
    state.achievementsError = String(error)
  } finally {
    if (request === state.achievementsRequest) {
      state.achievementsLoading = false
      redrawAchievements()
    }
  }
}

function matchesFilter(item: AchievementItem, filter: AchievementFilter): boolean {
  switch (filter) {
    case 'unlocked':
      return item.unlocked
    case 'in-progress':
      return !item.unlocked && (item.percent > 0 || item.progress > 0)
    case 'locked':
      return !item.unlocked && item.percent === 0 && item.progress === 0
    default:
      return true
  }
}

function matchesQuery(item: AchievementItem, query: string): boolean {
  if (!query) return true
  const q = query.toLowerCase()
  return (
    item.title.toLowerCase().includes(q) ||
    item.description.toLowerCase().includes(q) ||
    item.id.toLowerCase().includes(q) ||
    `#${item.id}`.includes(q)
  )
}

function renderAchievementCard(item: AchievementItem): string {
  const stateClass = item.unlocked ? 'is-unlocked' : item.percent > 0 ? 'is-progress' : 'is-locked'
  const platClass = item.platinum ? ' is-platinum' : ''
  const pct = Math.max(0, Math.min(100, item.percent))
  const statusLabel = item.unlocked
    ? item.platinum
      ? tx('Platinum')
      : tx('Unlocked')
    : item.maxProgress > 1
      ? `${item.progress}/${item.maxProgress} (${pct}%)`
      : `${pct}%`
  const unlockedDate = item.unlocked ? formatUnlockDate(item.unlockedAt) : ''
  const badgeInner = item.unlocked ? icons.trophy : `#${esc(item.id)}`

  return `<article class="achievement-card ${stateClass}${platClass}">
    <div class="achievement-left">
      <div class="achievement-badge" aria-hidden="true">${badgeInner}</div>
      <div class="achievement-body">
        <div class="achievement-title-row">
          <h3 class="achievement-title">${esc(item.title)}</h3>
          ${item.platinum ? `<span class="runtime-tag">${tx('Platinum')}</span>` : ''}
          ${item.gamerscore != null ? `<span class="achievements-gs">${item.gamerscore}G</span>` : ''}
        </div>
        <p class="achievement-desc">${esc(item.description)}</p>
        <p class="achievement-meta">ID #${esc(item.id)}${item.nameHash ? ` · 0x${item.nameHash.toString(16).toUpperCase().padStart(8, '0')}` : ''}</p>
      </div>
    </div>
    <div class="achievement-right">
      <span class="achievement-status">${statusLabel}</span>
      <div class="achievement-progress-track" aria-hidden="true">
        <div class="achievement-progress-fill" style="width:${pct}%"></div>
      </div>
      ${unlockedDate ? `<span class="achievement-date">${esc(unlockedDate)}</span>` : ''}
    </div>
  </article>`
}

function renderSummary(ov: AchievementsOverview | undefined, dataDir: string, disabled: string): string {
  const unlocked = ov?.unlocked ?? 0
  const total = ov?.total ?? 0
  const pct = ov?.completionPercent ?? 0
  const hasGs = (ov?.totalGamerscore ?? 0) > 0
  const canReset = !disabled && !!ov && ov.unlocked > 0

  return `<section class="card achievements-summary" aria-labelledby="achievements-heading">
    <div class="achievements-summary-head">
      <div class="achievements-headline">
        <span class="achievements-trophy-icon" aria-hidden="true">${icons.trophy}</span>
        <div>
          <div class="achievements-kpis">
            <h2 id="achievements-heading" tabindex="-1">${tx('{0} / {1} Unlocked', unlocked, total)}</h2>
            <span class="achievements-pct">${pct}%</span>
            ${hasGs ? `<span class="achievements-gs">${ov!.earnedGamerscore} / ${ov!.totalGamerscore}G</span>` : ''}
          </div>
          <p class="achievements-path"><bdi dir="ltr">${esc(ov?.filePath || dataDir)}</bdi></p>
        </div>
      </div>
      <div class="runtime-actions">
        <button type="button" class="btn sm" data-action="achievements-refresh"${state.achievementsLoading ? ' disabled' : ''}>${icons.refresh}<span>${tx('Refresh')}</span></button>
        <button type="button" class="btn sm" data-action="achievements-open">${icons.folder}<span>${tx('Open folder')}</span></button>
        <button type="button" class="btn sm" data-action="achievements-reset"${canReset ? '' : ' disabled'}>${icons.revert}<span>${tx('Reset')}</span></button>
      </div>
    </div>
    <div class="achievements-bar-track" role="progressbar" aria-valuenow="${pct}" aria-valuemin="0" aria-valuemax="100">
      <div class="achievements-bar-fill" style="width:${pct}%"></div>
    </div>
    ${state.achievementsError ? `<p class="runtime-files-note" role="alert">${esc(backendText(state.achievementsError))}</p>` : ''}
  </section>`
}

function renderAchievementsList(): string {
  const ov = state.achievementsOverview
  const items = ov?.achievements ?? []
  const query = state.achievementsSearch.trim()
  const visible = items
    .filter(item => matchesFilter(item, state.achievementsFilter) && matchesQuery(item, query))
    .slice()
    .sort((a, b) => {
      if (a.unlocked !== b.unlocked) return a.unlocked ? -1 : 1
      if (a.unlocked && b.unlocked && a.unlockedAt !== b.unlockedAt) {
        return (b.unlockedAt ?? 0) - (a.unlockedAt ?? 0)
      }
      return a.index - b.index
    })

  if (state.achievementsLoading && !ov) {
    return `<div class="achievements-empty">${tx('Loading achievements…')}</div>`
  }
  if (items.length === 0) {
    return `<div class="achievements-empty">
      <p>${tx('No achievements registered yet. Start the game once to register its achievements automatically, or press F10 → Achievements in game.')}</p>
    </div>`
  }
  if (visible.length === 0) {
    return `<div class="achievements-empty">${tx('No achievements match the current filter.')}</div>`
  }
  return `<div class="achievements-list">${visible.map(renderAchievementCard).join('')}</div>`
}

function updateAchievementsList(): void {
  const host = document.getElementById('achievements-list-wrap')
  if (host) host.innerHTML = renderAchievementsList()
}

function renderAchievements(): string {
  const dataDir = state.config.paths.dataDir
  if (!dataDir) {
    return `<section class="achievements-page">
      <div class="achievements-empty">
        <p>${tx('Choose your data folder first to view saved achievements.')}</p>
        <button type="button" class="btn sm" data-jump-settings="folders" data-focus-path="dataDir">${tx('Choose data folder')}</button>
      </div>
    </section>`
  }

  const ov = state.achievementsOverview
  const locked = state.achievementsBusy || isBusyProcess() || state.runtimeBusy || state.updateInstalling
  const disabled = locked ? ' disabled' : ''
  const items = ov?.achievements ?? []
  const unlockedCount = items.filter(a => a.unlocked).length
  const inProgressCount = items.filter(a => !a.unlocked && (a.percent > 0 || a.progress > 0)).length
  const lockedCount = items.length - unlockedCount - inProgressCount

  const filters: [AchievementFilter, string, number][] = [
    ['all', t('All'), items.length],
    ['unlocked', t('Unlocked'), unlockedCount],
    ['in-progress', t('In progress'), inProgressCount],
    ['locked', t('Locked'), lockedCount],
  ]

  const toolbar = `<div class="achievements-toolbar">
    <div class="achievements-filters" role="group" aria-label="${tx('Filter achievements')}">
      ${filters
        .map(
          ([key, label, count]) => `<button type="button" class="achievements-filter" data-action="achievements-filter" data-filter="${key}" aria-pressed="${state.achievementsFilter === key}">
            <span>${esc(label)}</span>
            <span class="achievements-filter-count">${count}</span>
          </button>`,
        )
        .join('')}
    </div>
    <div class="achievements-search">
      ${icons.search}
      <input type="search" id="achievements-search" value="${esc(state.achievementsSearch)}" placeholder="${tx('Search achievements…')}" aria-label="${tx('Search achievements…')}" />
    </div>
  </div>`

  return `<div class="achievements-page">
    ${renderSummary(ov, dataDir, disabled)}
    ${toolbar}
    <div id="achievements-list-wrap">${renderAchievementsList()}</div>
  </div>`
}

async function runAchievementAction(name: string, triggerBtn?: HTMLButtonElement): Promise<void> {
  const dataDir = state.config.paths.dataDir
  if (!dataDir) return
  switch (name) {
    case 'achievements-refresh':
      await refreshAchievements()
      break
    case 'achievements-open':
      try {
        await openAchievementsFolder(dataDir)
      } catch (error) {
        setNotice(error, true)
      }
      break
    case 'achievements-filter': {
      const next = (triggerBtn?.dataset.filter as AchievementFilter) || 'all'
      state.achievementsFilter = next
      views.renderPane()
      break
    }
    case 'achievements-reset': {
      if (state.achievementsBusy || isBusyProcess()) return
      if (!window.confirm(t('Reset all local achievement progress for this game?'))) return
      state.achievementsBusy = true
      views.renderPane()
      try {
        state.achievementsOverview = await resetAchievements(dataDir)
        setNotice(t('Local achievements reset.'))
      } catch (error) {
        setNotice(error, true)
      } finally {
        state.achievementsBusy = false
        redrawAchievements()
      }
      break
    }
  }
}

const achievementsPage: Page = {
  render: renderAchievements,
  restoreFocus: false,
}

export { achievementsPage, refreshAchievements, runAchievementAction, updateAchievementsList }

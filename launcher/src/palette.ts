import type { PresetId, Theme, Values } from './types'

export interface ThemeTokenMeta {
  key: string
  label: string
  group: 'core' | 'detail'
}

export interface PalettePreset {
  id: PresetId
  name: string
  tagline: string
  scheme: 'dark' | 'light'
  tokens: Record<string, string>
}

export const THEME_TOKENS: ThemeTokenMeta[] = [
  { key: 'bg', label: 'Base', group: 'core' },
  { key: 'surface', label: 'Surface', group: 'core' },
  { key: 'fg', label: 'Text', group: 'core' },
  { key: 'accent', label: 'Accent', group: 'core' },
  { key: 'bg-elevated', label: 'Panel', group: 'detail' },
  { key: 'surface-hover', label: 'Surface Hover', group: 'detail' },
  { key: 'border', label: 'Hairline', group: 'detail' },
  { key: 'border-strong', label: 'Strong Border', group: 'detail' },
  { key: 'fg-muted', label: 'Muted Text', group: 'detail' },
  { key: 'fg-subtle', label: 'Subtle Text', group: 'detail' },
  { key: 'accent-fg', label: 'Accent Text', group: 'detail' },
  { key: 'ok', label: 'Ready / OK', group: 'detail' },
  { key: 'warn', label: 'Caution', group: 'detail' },
  { key: 'danger', label: 'Error', group: 'detail' },
]

export const CORE_TOKEN_KEYS = ['bg', 'surface', 'fg', 'accent'] as const

export const PALETTE_PRESETS: PalettePreset[] = [
  {
    id: 'ember',
    name: 'Ember',
    tagline: 'Dark volcanic charcoal & orange',
    scheme: 'dark',
    tokens: {
      bg: '#0c0b0a',
      'bg-elevated': '#141210',
      surface: '#1c1917',
      'surface-hover': '#26221f',
      border: '#2a2522',
      'border-strong': '#433b35',
      fg: '#f5f2ee',
      'fg-muted': '#a89f96',
      'fg-subtle': '#978b80',
      accent: '#f97316',
      'accent-fg': '#140900',
      ok: '#4ade80',
      warn: '#fbbf24',
      danger: '#f87171',
    },
  },
  {
    id: 'obsidian',
    name: 'Obsidian',
    tagline: 'Deep matte black',
    scheme: 'dark',
    tokens: {
      bg: '#0c0c0c',
      'bg-elevated': '#121212',
      surface: '#181818',
      'surface-hover': '#222222',
      border: '#262626',
      'border-strong': '#3e3e3e',
      fg: '#f2f2f2',
      'fg-muted': '#a3a3a3',
      'fg-subtle': '#939393',
      accent: '#f5f5f5',
      'accent-fg': '#0c0c0c',
      ok: '#7fa68a',
      warn: '#bfa06c',
      danger: '#bf7575',
    },
  },
  {
    id: 'paper',
    name: 'Paper',
    tagline: 'Warm editorial white',
    scheme: 'light',
    tokens: {
      bg: '#f7f6f3',
      'bg-elevated': '#fdfdfc',
      surface: '#efede8',
      'surface-hover': '#e5e2db',
      border: '#dedbd4',
      'border-strong': '#b5b0a6',
      fg: '#141413',
      'fg-muted': '#52504c',
      'fg-subtle': '#645f58',
      accent: '#141413',
      'accent-fg': '#fdfdfc',
      ok: '#3f6b4b',
      warn: '#76531c',
      danger: '#943d3d',
    },
  },
  {
    id: 'zinc',
    name: 'Zinc',
    tagline: 'Cool neutral dark',
    scheme: 'dark',
    tokens: {
      bg: '#18181b',
      'bg-elevated': '#1f1f23',
      surface: '#27272c',
      'surface-hover': '#313138',
      border: '#32323a',
      'border-strong': '#4d4d59',
      fg: '#f4f4f6',
      'fg-muted': '#a1a1aa',
      'fg-subtle': '#9a9aa5',
      accent: '#f4f4f6',
      'accent-fg': '#18181b',
      ok: '#7ea68d',
      warn: '#c2a46e',
      danger: '#cf8287',
    },
  },
  {
    id: 'chalk',
    name: 'Chalk',
    tagline: 'Crisp studio gray',
    scheme: 'light',
    tokens: {
      bg: '#e6e6e4',
      'bg-elevated': '#f0f0ee',
      surface: '#dcdcd9',
      'surface-hover': '#d0d0cc',
      border: '#c4c4c0',
      'border-strong': '#92928d',
      fg: '#171717',
      'fg-muted': '#4a4a48',
      'fg-subtle': '#575754',
      accent: '#1a1a1a',
      'accent-fg': '#f5f5f3',
      ok: '#386144',
      warn: '#724c15',
      danger: '#8c3838',
    },
  },
  {
    id: 'ink',
    name: 'Ink',
    tagline: 'Pure high-contrast B&W',
    scheme: 'dark',
    tokens: {
      bg: '#000000',
      'bg-elevated': '#080808',
      surface: '#111111',
      'surface-hover': '#1d1d1d',
      border: '#2c2c2c',
      'border-strong': '#686868',
      fg: '#ffffff',
      'fg-muted': '#c2c2c2',
      'fg-subtle': '#808080',
      accent: '#ffffff',
      'accent-fg': '#000000',
      ok: '#ffffff',
      warn: '#b8b8b8',
      danger: '#ffffff',
    },
  },
  {
    id: 'vice',
    name: 'Vice',
    tagline: 'Neon pink and turquoise',
    scheme: 'dark',
    tokens: {
      bg: '#100d20',
      'bg-elevated': '#19152c',
      surface: '#27203e',
      'surface-hover': '#352c4d',
      border: '#3e3355',
      'border-strong': '#67577b',
      fg: '#fbf4ff',
      'fg-muted': '#c5badc',
      'fg-subtle': '#a396bf',
      accent: '#ff82c1',
      'accent-fg': '#220c1b',
      ok: '#48ebde',
      warn: '#ffcb77',
      danger: '#ff919c',
    },
  },
  {
    id: 'midnight',
    name: 'Midnight',
    tagline: 'Ink blue and sky',
    scheme: 'dark',
    tokens: {
      bg: '#090f1a',
      'bg-elevated': '#0e1828',
      surface: '#172439',
      'surface-hover': '#20314c',
      border: '#283e5c',
      'border-strong': '#455f82',
      fg: '#eff6ff',
      'fg-muted': '#b6c6db',
      'fg-subtle': '#8fa7c6',
      accent: '#83baff',
      'accent-fg': '#071529',
      ok: '#70dfc2',
      warn: '#ffd489',
      danger: '#ff9999',
    },
  },
  {
    id: 'forest',
    name: 'Forest',
    tagline: 'Pine and fern',
    scheme: 'dark',
    tokens: {
      bg: '#0b1511',
      'bg-elevated': '#111e18',
      surface: '#1b2c23',
      'surface-hover': '#263c30',
      border: '#314737',
      'border-strong': '#4e705c',
      fg: '#f3fbf4',
      'fg-muted': '#b4cebf',
      'fg-subtle': '#93ab9a',
      accent: '#9ee09a',
      'accent-fg': '#0e2214',
      ok: '#8de5c8',
      warn: '#ffcb77',
      danger: '#ffa192',
    },
  },
  {
    id: 'crimson',
    name: 'Crimson',
    tagline: 'Garnet and rose',
    scheme: 'dark',
    tokens: {
      bg: '#170e11',
      'bg-elevated': '#211519',
      surface: '#322126',
      'surface-hover': '#422a32',
      border: '#4e333c',
      'border-strong': '#755461',
      fg: '#fff2f5',
      'fg-muted': '#d6bdc4',
      'fg-subtle': '#b69aa3',
      accent: '#ff7787',
      'accent-fg': '#230a10',
      ok: '#7fdfb3',
      warn: '#ffd28a',
      danger: '#ffa476',
    },
  },
  {
    id: 'violet',
    name: 'Violet',
    tagline: 'Iris and lilac',
    scheme: 'dark',
    tokens: {
      bg: '#130f1c',
      'bg-elevated': '#1d1729',
      surface: '#2a223a',
      'surface-hover': '#372d4b',
      border: '#47395b',
      'border-strong': '#665483',
      fg: '#faf7ff',
      'fg-muted': '#cbbddf',
      'fg-subtle': '#aa9bbe',
      accent: '#c599ff',
      'accent-fg': '#200c35',
      ok: '#8bebc9',
      warn: '#ffd389',
      danger: '#ff969c',
    },
  },
  {
    id: 'sunset',
    name: 'Sunset',
    tagline: 'Amber and terracotta',
    scheme: 'dark',
    tokens: {
      bg: '#1b120d',
      'bg-elevated': '#271a13',
      surface: '#38261b',
      'surface-hover': '#483123',
      border: '#573f2e',
      'border-strong': '#805b43',
      fg: '#fff5e4',
      'fg-muted': '#e2c5ac',
      'fg-subtle': '#bda186',
      accent: '#ffb54c',
      'accent-fg': '#291303',
      ok: '#99e5ae',
      warn: '#ffdb83',
      danger: '#ff9680',
    },
  },
  {
    id: 'arctic',
    name: 'Arctic',
    tagline: 'Ice blue and slate',
    scheme: 'light',
    tokens: {
      bg: '#e4edf5',
      'bg-elevated': '#f6faff',
      surface: '#e4effa',
      'surface-hover': '#d7e6f6',
      border: '#c1d2e4',
      'border-strong': '#92aabe',
      fg: '#122437',
      'fg-muted': '#405970',
      'fg-subtle': '#4a6075',
      accent: '#145487',
      'accent-fg': '#ffffff',
      ok: '#136442',
      warn: '#764505',
      danger: '#9d2640',
    },
  },
  {
    id: 'mint',
    name: 'Mint',
    tagline: 'Sea glass and jade',
    scheme: 'light',
    tokens: {
      bg: '#e6f3ec',
      'bg-elevated': '#f8fdfa',
      surface: '#e1f1e9',
      'surface-hover': '#d3e8de',
      border: '#bed8cd',
      'border-strong': '#87afa0',
      fg: '#102d23',
      'fg-muted': '#37594d',
      'fg-subtle': '#4a675b',
      accent: '#006346',
      'accent-fg': '#ffffff',
      ok: '#116341',
      warn: '#754700',
      danger: '#a32c43',
    },
  },
]

const HEX_RE = /^#[\da-f]{6}$/i

export function isValidHex(value: string): boolean {
  return HEX_RE.test(value.trim())
}

export function normalizeHex(value: string): string {
  return value.trim().toLowerCase()
}

export function getPreset(id: PresetId): PalettePreset {
  return PALETTE_PRESETS.find(preset => preset.id === id) ?? PALETTE_PRESETS[0]
}

const INK_PRESET = getPreset('ink')

function matchesPresetColors(colors: Values, preset: PalettePreset): boolean {
  return THEME_TOKENS.every(({ key }) => {
    const actual = colors[key]
    return typeof actual === 'string' && actual.toLowerCase() === preset.tokens[key].toLowerCase()
  })
}

export function detectActivePreset(theme: Theme): PresetId {
  if (theme.preset === 'obsidian' && matchesPresetColors(theme.colors, INK_PRESET)) {
    return 'ink'
  }
  const found = PALETTE_PRESETS.find(preset => preset.id === theme.preset)
  return found ? found.id : 'ember'
}

export function hasCustomTokenOverrides(theme: Theme): boolean {
  const active = detectActivePreset(theme)
  const tokens = getPreset(active).tokens
  return Object.entries(theme.colors).some(([key, value]) => tokens[key] !== value.toLowerCase())
}

export function buildThemeForPreset(id: PresetId): Theme {
  return { preset: id, colors: {} }
}

export function resolveEffectiveTokens(theme: Theme): Record<string, string> {
  const active = detectActivePreset(theme)
  const base = getPreset(active).tokens
  const resolved: Record<string, string> = { ...base }
  for (const { key } of THEME_TOKENS) {
    const override = theme.colors[key]
    if (override && isValidHex(override)) {
      resolved[key] = normalizeHex(override)
    }
  }
  return resolved
}

export function contrastInkForHex(hex: string): string {
  const clean = hex.replace('#', '')
  const r = Number.parseInt(clean.slice(0, 2), 16)
  const g = Number.parseInt(clean.slice(2, 4), 16)
  const b = Number.parseInt(clean.slice(4, 6), 16)
  const luminance = (0.2126 * r + 0.7152 * g + 0.0722 * b) / 255
  return luminance > 0.54 ? '#0c0c0c' : '#ffffff'
}

export function applyThemeToDocument(theme: Theme): void {
  const root = document.documentElement
  const active = detectActivePreset(theme)
  root.dataset.theme = active
  root.style.colorScheme = getPreset(active).scheme
  const resolved = resolveEffectiveTokens(theme)
  for (const { key } of THEME_TOKENS) {
    root.style.setProperty('--' + key, resolved[key])
  }
}

export function formatCssTokensSnippet(theme: Theme): string {
  const active = getPreset(detectActivePreset(theme))
  const resolved = resolveEffectiveTokens(theme)
  const lines = THEME_TOKENS.map(({ key }) => `  --${key}: ${resolved[key]};`)
  return `/* VODKA Launcher — ${active.name} Palette */\n:root {\n  color-scheme: ${active.scheme};\n${lines.join('\n')}\n}\n`
}

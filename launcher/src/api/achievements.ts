import { invoke } from '@tauri-apps/api/core'

export interface AchievementItem {
  index: number
  xboxId: number
  id: string
  nameHash: number
  title: string
  description: string
  gamerscore: number | null
  progress: number
  maxProgress: number
  percent: number
  unlocked: boolean
  platinum: boolean
  unlockedAt: number | null
  updatedAt: number
}

export interface AchievementsOverview {
  titleId: string
  filePath: string
  catalogPath: string
  fileExists: boolean
  hasCatalog: boolean
  total: number
  unlocked: number
  inProgress: number
  completionPercent: number
  earnedGamerscore: number
  totalGamerscore: number
  updatedAt: number
  achievements: AchievementItem[]
}

export const getAchievements = (dataDir: string) =>
  invoke<AchievementsOverview>('get_achievements', { dataDir })

export const openAchievementsFolder = (dataDir: string) =>
  invoke<void>('open_achievements_folder', { dataDir })

export const resetAchievements = (dataDir: string) =>
  invoke<AchievementsOverview>('reset_achievements', { dataDir })

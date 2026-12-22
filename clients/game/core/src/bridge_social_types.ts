import type { SubAppPlayerInfo, SubAppRewardGrantedEvent } from '@kxed/solid'

import type { GameShareMethod, GameSharePayload } from './bridge_types.js'

export const GAME_SOCIAL_CAPABILITIES = [
  'session.ticket',
  'score.submit',
  'milestone.report',
  'daily.get_config',
  'leaderboard.query',
  'leaderboard.set_region_state',
  'reward.get_policy',
  'reward.request',
  'reward.check_status',
  'host.open_auth',
  'share.invoke',
  'analytics.track',
] as const

export type GameSocialCapability = (typeof GAME_SOCIAL_CAPABILITIES)[number]

export type GameEntrySource = 'direct' | 'challenge' | 'assist' | 'daily'

export const GAME_SOCIAL_LAUNCH_PARAM_KEYS = [
  'entry_source',
  'challenge_id',
  'inviter_name',
  'target_score',
  'assist_token',
  'region_state',
  'server_date',
] as const

export type GameSocialLaunchParamKey = (typeof GAME_SOCIAL_LAUNCH_PARAM_KEYS)[number]

export interface GameSocialLaunchParams {
  entry_source?: GameEntrySource
  challenge_id?: string
  inviter_name?: string
  target_score?: string
  assist_token?: string
  region_state?: string
  server_date?: string
  [key: string]: string | undefined
}

export const GAME_SOCIAL_ALLOWED_EVENTS = [
  'revive_prompt',
  'revive_granted',
  'revive_declined',
  'prop_unlock',
  'share_trigger',
  'share_complete',
  'share_cancel',
  'leaderboard_open',
  'rival_surpassed',
  'daily_clear',
  'auth_prompt',
  'auth_complete',
  'region_state_select',
  'challenge_accept',
  'assist_pending',
] as const

export interface GameSessionTicketOptions {
  forceRefresh?: boolean
  mode?: string
  periodId?: string
}

export interface GameRunSummary {
  durationMs?: number
  cleared?: boolean
  attempts?: number
  grantTokens?: readonly string[]
  reviveCount?: number
  propUses?: Record<string, number>
  extra?: Record<string, unknown>
}

export interface GameTeamDelta {
  stateCode: string
  scoreDelta?: number
  clearDelta?: number
  teamRank?: number
  teamTotalScore?: number
  teamClearCount?: number
}

export interface GameDailyConfigRequest {
  mode?: string
  periodId?: string
}

export interface GameDailySelfStatus {
  attempted: boolean
  cleared: boolean
  attempts: number
  bestScore?: number
  rank?: number
}

export interface GameDailyConfig {
  periodId: string
  dailySeed: string | number
  serverNowMs: number
  resetAtMs: number
  resetInMs: number
  timezone: string
  participantCount: number
  clearCount: number
  selfStatus: GameDailySelfStatus
  standalone?: boolean
}

export type GameLeaderboardScope = 'global' | 'region_state' | 'friends' | 'team_state'

export type GameLeaderboardPeriod = 'daily' | 'weekly' | 'all_time'

export type GameLeaderboardEntryKind = 'player' | 'system'

export interface GameLeaderboardQuery {
  scope: GameLeaderboardScope
  mode?: string
  period?: GameLeaderboardPeriod
  periodId?: string
  regionState?: string
  limit?: number
  aroundScore?: number
  rivalsLimit?: number
}

export interface GameLeaderboardPlayerEntry {
  kind: 'player'
  rank: number
  score: number
  playerId: string
  nickname?: string
  avatarNo?: number
  regionState?: string
  isSelf?: boolean
  cleared?: boolean
  achievedAtMs?: number
}

export interface GameLeaderboardSystemTargetEntry {
  kind: 'system'
  score: number
  targetKey: string
  isSelf?: false
}

export type GameLeaderboardEntry = GameLeaderboardPlayerEntry | GameLeaderboardSystemTargetEntry

export interface GameRegionTeamEntry {
  rank: number
  stateCode: string
  clearCount: number
  participants: number
  totalScore: number
  isSelfTeam?: boolean
}

export interface GameLeaderboardSelf {
  ranked: boolean
  rank?: number
  estimatedRank?: number
  score?: number
  regionState?: string
  isGuest: boolean
}

export interface GameLeaderboardResult {
  scope: GameLeaderboardScope
  period: GameLeaderboardPeriod
  periodId: string
  entries: readonly GameLeaderboardEntry[]
  rivals: readonly GameLeaderboardEntry[]
  teamEntries?: readonly GameRegionTeamEntry[]
  self?: GameLeaderboardSelf
  totalPlayers: number
  updatedAtMs?: number
  standalone?: boolean
}

export interface GameSetRegionStatePayload {
  regionState: string
}

export type GameSetRegionStateFailureReason =
  | 'cooldown'
  | 'invalid_region'
  | 'auth_required'
  | 'standalone'

export interface GameSetRegionStateResult {
  ok: boolean
  regionState: string
  cooldownUntilMs?: number
  reason?: GameSetRegionStateFailureReason
  standalone?: boolean
}

export type GameRewardMode = 'light_share' | 'assist_share' | 'rewarded_ad' | 'hybrid'

export type GameRewardUnavailableReason =
  | 'run_limit_reached'
  | 'daily_limit_reached'
  | 'cooldown'
  | 'auth_required'
  | 'disabled'
  | 'standalone'

export interface GameRewardPolicyRequest {
  placement: string
  playSessionId?: string
}

export interface GameRewardPolicy {
  placement: string
  mode: GameRewardMode
  perRunLimit: number
  dailyLimit: number
  usedInRun: number
  usedToday: number
  remainingInRun: number
  remainingToday: number
  cooldownSec?: number
  requiredAssists?: number
  eligible: boolean
  unavailableReason?: GameRewardUnavailableReason
  standalone?: boolean
}

export interface GameRewardRequestPayload {
  placement: string
  playSessionId: string
  idempotencyKey: string
  share?: GameSharePayload
}

export type GameRewardRequestStatus =
  | 'granted'
  | 'pending_assist'
  | 'cancelled'
  | 'denied'
  | 'unavailable'

export type GameRewardRequestReason =
  | 'cancelled'
  | 'share_failed'
  | 'run_limit_reached'
  | 'daily_limit_reached'
  | 'cooldown'
  | 'auth_required'
  | 'invalid_session'
  | 'disabled'
  | 'standalone'

export interface GameRewardRequestResult {
  status: GameRewardRequestStatus
  placement: string
  mode: GameRewardMode
  grantToken?: string
  assistToken?: string
  shareMethod?: GameShareMethod
  remainingInRun?: number
  remainingToday?: number
  expiresAtMs?: number
  reason?: GameRewardRequestReason
  standalone?: boolean
}

export interface GameRewardCheckStatusPayload {
  assistToken: string
  placement?: string
  playSessionId?: string
}

export type GameRewardAssistStatus = 'pending' | 'granted' | 'expired' | 'not_found'

export interface GameRewardStatusResult {
  status: GameRewardAssistStatus
  assistToken: string
  placement?: string
  grantToken?: string
  helperCount?: number
  requiredAssists?: number
  expiresAtMs?: number
  standalone?: boolean
}

export type GameOpenAuthReason =
  | 'lock_rank'
  | 'assist_share'
  | 'save_progress'
  | 'team_rank'
  | (string & {})

export interface GameOpenAuthPayload {
  reason?: GameOpenAuthReason
  playSessionId?: string
}

export interface GameOpenAuthResult {
  opened: boolean
  authenticated?: boolean
  player?: SubAppPlayerInfo
  standalone?: boolean
}

export type GameRewardGrantedPayload = Omit<SubAppRewardGrantedEvent, 'type'>

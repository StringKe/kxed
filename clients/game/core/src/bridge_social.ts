import type { SubAppBridge } from '@kxed/solid'
import type {
  GameDailyConfig,
  GameDailyConfigRequest,
  GameLeaderboardPeriod,
  GameLeaderboardQuery,
  GameLeaderboardResult,
  GameOpenAuthPayload,
  GameOpenAuthResult,
  GameRewardCheckStatusPayload,
  GameRewardPolicy,
  GameRewardPolicyRequest,
  GameRewardRequestPayload,
  GameRewardRequestResult,
  GameRewardStatusResult,
  GameSetRegionStateResult,
  GameTeamDelta,
} from './bridge_social_types.js'
import type {
  GameMilestonePayload,
  GameMilestoneResult,
  GameScorePayload,
  GameScoreResult,
} from './bridge_types.js'

function asRecord(value: unknown): Record<string, unknown> | null {
  return value && typeof value === 'object' && !Array.isArray(value) ? (value as Record<string, unknown>) : null
}

function asFiniteNumber(value: unknown): number | undefined {
  return typeof value === 'number' && Number.isFinite(value) ? value : undefined
}

function asNonEmptyString(value: unknown): string | undefined {
  return typeof value === 'string' && value.trim() ? value.trim() : undefined
}

function parseTeamDelta(value: unknown): GameTeamDelta | undefined {
  const rec = asRecord(value)
  if (!rec) return undefined
  const stateCode = asNonEmptyString(rec.stateCode)
  if (!stateCode) return undefined
  return {
    stateCode,
    ...(asFiniteNumber(rec.scoreDelta) !== undefined ? { scoreDelta: rec.scoreDelta as number } : {}),
    ...(asFiniteNumber(rec.clearDelta) !== undefined ? { clearDelta: rec.clearDelta as number } : {}),
    ...(asFiniteNumber(rec.teamRank) !== undefined ? { teamRank: rec.teamRank as number } : {}),
    ...(asFiniteNumber(rec.teamTotalScore) !== undefined ? { teamTotalScore: rec.teamTotalScore as number } : {}),
    ...(asFiniteNumber(rec.teamClearCount) !== undefined ? { teamClearCount: rec.teamClearCount as number } : {}),
  }
}

function requireNonEmpty(value: string, label: string): string {
  const trimmed = typeof value === 'string' ? value.trim() : ''
  if (!trimmed) throw new RangeError(`${label} must be a non-empty string`)
  return trimmed
}

export function normalizeScoreResult(raw: unknown): GameScoreResult {
  const rec = asRecord(raw)
  const accepted = rec && typeof rec.accepted === 'boolean' ? rec.accepted : true
  const teamDelta = rec ? parseTeamDelta(rec.teamDelta) : undefined
  return {
    accepted,
    ...(rec && typeof rec.ranked === 'boolean' ? { ranked: rec.ranked } : {}),
    ...(rec && asFiniteNumber(rec.rank) !== undefined ? { rank: rec.rank as number } : {}),
    ...(rec && asFiniteNumber(rec.estimatedRank) !== undefined ? { estimatedRank: rec.estimatedRank as number } : {}),
    ...(rec && asFiniteNumber(rec.bestScore) !== undefined ? { bestScore: rec.bestScore as number } : {}),
    ...(rec && typeof rec.isNewBest === 'boolean' ? { isNewBest: rec.isNewBest } : {}),
    ...(rec && asFiniteNumber(rec.totalPlayers) !== undefined ? { totalPlayers: rec.totalPlayers as number } : {}),
    ...(teamDelta ? { teamDelta } : {}),
    ...(rec && typeof rec.requiresAuthToRank === 'boolean' ? { requiresAuthToRank: rec.requiresAuthToRank } : {}),
    raw,
  }
}

export function normalizeMilestoneResult(raw: unknown): GameMilestoneResult {
  const rec = asRecord(raw)
  const accepted = rec && typeof rec.accepted === 'boolean' ? rec.accepted : true
  const teamDelta = rec ? parseTeamDelta(rec.teamDelta) : undefined
  const unlockedIds =
    rec && Array.isArray(rec.unlockedIds)
      ? rec.unlockedIds.filter((item): item is string => typeof item === 'string' && item.length > 0)
      : undefined
  return {
    accepted,
    ...(rec && typeof rec.firstTime === 'boolean' ? { firstTime: rec.firstTime } : {}),
    ...(unlockedIds ? { unlockedIds } : {}),
    ...(teamDelta ? { teamDelta } : {}),
    raw,
  }
}

export interface GameSocialMethods {
  submitScore(payload: GameScorePayload): Promise<GameScoreResult>
  reportMilestone(payload: GameMilestonePayload): Promise<GameMilestoneResult>
  getDailyConfig(request?: GameDailyConfigRequest): Promise<GameDailyConfig | null>
  queryLeaderboard(query: GameLeaderboardQuery): Promise<GameLeaderboardResult>
  setRegionState(regionState: string): Promise<GameSetRegionStateResult>
  getRewardPolicy(request: GameRewardPolicyRequest): Promise<GameRewardPolicy>
  requestReward(payload: GameRewardRequestPayload): Promise<GameRewardRequestResult>
  checkRewardStatus(payload: GameRewardCheckStatusPayload): Promise<GameRewardStatusResult>
  openAuth(payload?: GameOpenAuthPayload): Promise<GameOpenAuthResult>
}

export function createGameSocialMethods(slug: string, subApp: SubAppBridge): GameSocialMethods {
  return {
    async submitScore(payload: GameScorePayload): Promise<GameScoreResult> {
      if (!Number.isFinite(payload.score) || payload.score < 0) {
        throw new RangeError(`score must be a finite non-negative number, got ${payload.score}`)
      }
      if (subApp.mode === 'standalone') return { accepted: false, standalone: true }
      const raw = await subApp.requestCapability('score.submit', {
        slug,
        trustLevel: 'untrusted_client',
        ...payload,
      })
      return normalizeScoreResult(raw)
    },

    async reportMilestone(payload: GameMilestonePayload): Promise<GameMilestoneResult> {
      if (!payload.milestone || !payload.milestone.trim()) {
        throw new RangeError('milestone must be a non-empty string')
      }
      if (subApp.mode === 'standalone') return { accepted: false, standalone: true }
      const raw = await subApp.requestCapability('milestone.report', {
        slug,
        trustLevel: 'untrusted_client',
        ...payload,
      })
      return normalizeMilestoneResult(raw)
    },

    async getDailyConfig(request?: GameDailyConfigRequest): Promise<GameDailyConfig | null> {
      if (subApp.mode === 'standalone') return null
      const res = await subApp.requestCapability<GameDailyConfig>('daily.get_config', {
        slug,
        ...(request ?? {}),
      })
      if (!res || typeof res.periodId !== 'string' || !res.periodId) return null
      return res
    },

    async queryLeaderboard(query: GameLeaderboardQuery): Promise<GameLeaderboardResult> {
      const period: GameLeaderboardPeriod = query.period ?? 'daily'
      if (subApp.mode === 'standalone') {
        return {
          scope: query.scope,
          period,
          periodId: query.periodId ?? '',
          entries: [],
          rivals: [],
          ...(query.scope === 'team_state' ? { teamEntries: [] } : {}),
          totalPlayers: 0,
          standalone: true,
        }
      }
      const res = await subApp.requestCapability<GameLeaderboardResult>('leaderboard.query', {
        slug,
        ...query,
        period,
      })
      return {
        ...res,
        scope: res?.scope ?? query.scope,
        period: res?.period ?? period,
        periodId: res?.periodId ?? query.periodId ?? '',
        entries: Array.isArray(res?.entries) ? res.entries : [],
        rivals: Array.isArray(res?.rivals) ? res.rivals : [],
        totalPlayers: typeof res?.totalPlayers === 'number' ? res.totalPlayers : 0,
      }
    },

    async setRegionState(regionState: string): Promise<GameSetRegionStateResult> {
      const trimmed = requireNonEmpty(regionState, 'regionState')
      if (subApp.mode === 'standalone') {
        return { ok: false, regionState: trimmed, reason: 'standalone', standalone: true }
      }
      return subApp.requestCapability<GameSetRegionStateResult>('leaderboard.set_region_state', {
        slug,
        regionState: trimmed,
      })
    },

    async getRewardPolicy(request: GameRewardPolicyRequest): Promise<GameRewardPolicy> {
      const placement = requireNonEmpty(request.placement, 'placement')
      if (subApp.mode === 'standalone') {
        return {
          placement,
          mode: 'light_share',
          perRunLimit: 0,
          dailyLimit: 0,
          usedInRun: 0,
          usedToday: 0,
          remainingInRun: 0,
          remainingToday: 0,
          eligible: false,
          unavailableReason: 'standalone',
          standalone: true,
        }
      }
      return subApp.requestCapability<GameRewardPolicy>('reward.get_policy', {
        slug,
        ...request,
        placement,
      })
    },

    async requestReward(payload: GameRewardRequestPayload): Promise<GameRewardRequestResult> {
      const placement = requireNonEmpty(payload.placement, 'placement')
      const playSessionId = requireNonEmpty(payload.playSessionId, 'playSessionId')
      const idempotencyKey = requireNonEmpty(payload.idempotencyKey, 'idempotencyKey')
      if (subApp.mode === 'standalone') {
        return {
          status: 'unavailable',
          placement,
          mode: 'light_share',
          reason: 'standalone',
          standalone: true,
        }
      }
      const res = await subApp.requestCapability<GameRewardRequestResult>('reward.request', {
        slug,
        ...payload,
        placement,
        playSessionId,
        idempotencyKey,
      })
      // 仅后端返回有效 grantToken 时才允许处于 granted，防止空凭证误发放。
      if (res?.status === 'granted' && !asNonEmptyString(res.grantToken)) {
        return {
          ...res,
          status: 'denied',
          grantToken: undefined,
          reason: res.reason ?? 'disabled',
        }
      }
      return res
    },

    async checkRewardStatus(payload: GameRewardCheckStatusPayload): Promise<GameRewardStatusResult> {
      const assistToken = requireNonEmpty(payload.assistToken, 'assistToken')
      if (subApp.mode === 'standalone') {
        return { status: 'not_found', assistToken, standalone: true }
      }
      const res = await subApp.requestCapability<GameRewardStatusResult>('reward.check_status', {
        slug,
        ...payload,
        assistToken,
      })
      if (res?.status === 'granted' && !asNonEmptyString(res.grantToken)) {
        return { ...res, status: 'pending', grantToken: undefined }
      }
      return res
    },

    async openAuth(payload?: GameOpenAuthPayload): Promise<GameOpenAuthResult> {
      if (subApp.mode === 'standalone') {
        return { opened: false, standalone: true }
      }
      return subApp.requestCapability<GameOpenAuthResult>('host.open_auth', {
        slug,
        ...(payload ?? {}),
      })
    },
  }
}

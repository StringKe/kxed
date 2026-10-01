import type { ActiveCommand } from '../protocol'

export const COMMAND_TIMEOUT_MS = 8000
const MAX_POST_REPLAYS = 1

export class LivecellTimeoutError extends Error {
  constructor() {
    super('Livecell command timed out')
    this.name = 'LivecellTimeoutError'
  }
}

export function claimPostReplay(command: ActiveCommand) {
  if (command.transport !== 'http' || command.replayCount >= MAX_POST_REPLAYS) return false
  command.replayCount += 1
  return true
}

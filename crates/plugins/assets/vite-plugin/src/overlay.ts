import type { ViteDevServer } from 'vite'

export interface ContractDiffSummary {
  changed: boolean
  apiVersionChanged: boolean
  added: string[]
  removed: string[]
}

export class OverlayReporter {
  private hasActiveError = false
  private readonly enabled: boolean

  constructor(enabled: boolean) {
    this.enabled = enabled
  }

  sendError(server: ViteDevServer | null, message: string, stack = ''): void {
    this.hasActiveError = true
    if (!this.enabled || !server) return
    server.ws.send({
      type: 'error',
      err: { message, stack },
    })
  }

  sendReady(server: ViteDevServer | null): void {
    const hadError = this.hasActiveError
    this.hasActiveError = false
    if (!server) return
    server.ws.send({ type: 'custom', event: 'kxed:ready', data: {} })
    if (hadError && this.enabled) {
      server.ws.send({ type: 'full-reload' })
    }
  }

  sendContractChanged(server: ViteDevServer | null, summary: ContractDiffSummary): void {
    if (!server) return
    server.ws.send({ type: 'custom', event: 'kxed:contract-changed', data: summary })
    if (summary.apiVersionChanged) {
      server.ws.send({ type: 'full-reload' })
    }
  }

  sendBackendRestart(server: ViteDevServer | null, pid: number): void {
    if (!server) return
    server.ws.send({ type: 'custom', event: 'kxed:backend-restart', data: { pid } })
  }
}

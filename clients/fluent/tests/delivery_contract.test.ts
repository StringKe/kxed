import { readFileSync } from 'node:fs'
import { expect, it } from 'vitest'
import { createDeliveryMessages, createFluentI18n } from '../src/index.js'

const contract = JSON.parse(
  readFileSync(new URL('../../../crates/plugins/src/i18n/release_contract.json', import.meta.url), 'utf8'),
) as { publicKeyBase64: string; build: number; maxClientBuild: number; files: Record<string, string> }

const CHANNEL = 'https://app.test/_delivery/updates/shop/stable'

function start(clientBuild: number) {
  return createFluentI18n({
    locale: 'zh-CN',
    resources: { en: 'title = Built in' },
    updates: createDeliveryMessages({
      channelUrl: CHANNEL,
      publicKeyBase64: contract.publicKeyBase64,
      clientBuild,
      fetch: async (url) => {
        const body = contract.files[url.slice(`${CHANNEL}/packs/messages/`.length)]
        return body === undefined ? new Response(null, { status: 404 }) : new Response(body)
      },
    }),
  })
}

it('换上 kxed 服务端真实签发的文案', async () => {
  const i18n = start(contract.maxClientBuild)
  expect(await i18n.updateMessages()).toEqual({ status: 'updated', build: contract.build })
  expect(i18n.t('title')).toBe('轨道点击')
  expect(i18n.t('score', { n: 1200 })).toBe('Score: 1,200')
})

it('超出适用范围的客户端保留自带文案', async () => {
  const i18n = start(contract.maxClientBuild + 1)
  expect(await i18n.updateMessages()).toMatchObject({ status: 'failed', reason: 'client_out_of_range' })
  expect(i18n.t('title')).toBe('Built in')
})

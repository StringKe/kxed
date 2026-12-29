import { readFileSync } from 'node:fs'
import { createRequire } from 'node:module'
import type axeCore from 'axe-core'
import type { Page } from 'playwright-core'
import { expect } from 'vite-plus/test'

declare global {
  interface Window {
    axe: typeof axeCore
  }
}

const AXE = readFileSync(createRequire(import.meta.url).resolve('axe-core/axe.min.js'), 'utf8')

// `scope` 是可选的 CSS 选择器，只检查它选中的子树，例如一条刚改成已读的通知。
// 配色以主题取值为准，不另设对比度下限，所以关掉 color-contrast；其余 WCAG A/AA 规则照常检查。
export async function axe(page: Page, scope: string | null = null) {
  // addScriptTag 会插入内联 <script>，被页面的 script-src 'self' 拦下；evaluate 经 DevTools 协议执行，不受页面 CSP 约束。
  await page.evaluate(AXE)
  const result = await page.evaluate((selector) => window.axe.run(selector ? { include: [selector] } : document, { runOnly: { type: 'tag', values: ['wcag2a', 'wcag2aa', 'wcag21a', 'wcag21aa', 'wcag22aa'] }, rules: { 'color-contrast': { enabled: false } }, resultTypes: ['violations'] }), scope)
  return result.violations.map((violation) => ({ id: violation.id, impact: violation.impact, nodes: violation.nodes.map((node) => ({ target: node.target.join(' '), html: node.html.slice(0, 160), data: node.any[0]?.data ?? null, summary: node.failureSummary })) }))
}

// 有违规就让用例失败，逐条打印规则 id 与节点选择器。
export async function expectAccessible(page: Page, scope: string | null = null) {
  const violations = await axe(page, scope)
  expect(violations.flatMap(({ id, nodes }) => nodes.map(({ target }) => `${id}: ${target}`))).toStrictEqual([])
}

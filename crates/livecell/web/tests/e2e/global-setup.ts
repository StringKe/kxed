import type { TestProject } from 'vite-plus/test/node'
import { launch, login, openFlyPage, type SeedAccount } from './support'

// 每个种子账户在整次运行里只在这里登录一次，结果经 provide 交给各文件的 signIn：各文件是独立模块，模块变量跨不了文件。
export default async function setup(project: TestProject) {
  // 只跑 foundation 的文件时没有这两个变量；fly-tenant 的文件自己检查，缺了就失败。
  if (!process.env.KXED_TEST_FLY_BASE_URL || !process.env.KXED_TEST_FLY_SEED_PASSWORD) return
  const browser = await launch()
  const signedIn = async (account: SeedAccount) => {
    const { context, page } = await openFlyPage(browser)
    await login(page, account)
    // 去掉 Livecell 自己的页面会话，每个 context 各建一个，与各自登录时一样：它有页面数与排队命令数的上限，不能由并发的用例分摊。
    const cookies = (await context.cookies()).filter(({ name }) => name !== 'kxed_livecell_session')
    return { cookies, home: page.url() }
  }
  try {
    project.provide('signedIn', { alice: await signedIn('alice'), bob: await signedIn('bob'), carol: await signedIn('carol'), olivia: await signedIn('olivia') })
  } finally {
    await browser.close()
  }
}

import { expect, it } from 'vite-plus/test'
import { collectionItem } from '../collection-item'

const mount = (list: object) => {
  const item = Object.assign(collectionItem({ open: false }), { $el: { parentElement: list } })
  item.init()
  return item
}

it('首批条目按服务端的初始状态，之后在同一列表里新建的条目直接展开', async () => {
  const list = {}
  const first = [mount(list), mount(list)]
  await Promise.resolve()
  expect([...first.map((item) => item.open), mount(list).open, mount({}).open]).toStrictEqual([false, false, true, false])
})

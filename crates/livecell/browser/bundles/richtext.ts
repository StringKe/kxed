// richtext bundle：富文本字段与详情页的正文显示。Jodit 本身是另一份文件，由字段按配置的版本加载。
import { richtext } from '../components/richtext'
import { defineRichHtml } from '../components/richtext/display'
import { withKxed } from './register'

withKxed((api) => {
  defineRichHtml()
  api.registerComponents?.((alpine, kxed) => alpine.data('kxedRichtext', () => richtext(kxed)), 'richtext')
})

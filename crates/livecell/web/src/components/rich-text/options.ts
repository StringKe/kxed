import type { LinkTargets, RichTextConfig } from './config'
import type { JoditStatic } from './loader'
import { dictionary } from './wording'

type Options = Record<string, unknown>

const plain = (value: unknown): value is Options => Object.prototype.toString.call(value) === '[object Object]'

// 后面的层覆盖前面的层：对象递归合并，数组、函数、Set 整个替换。
export function merge(base: Options, over: Options): Options {
  const result = { ...base }
  for (const [key, value] of Object.entries(over)) {
    const current = result[key]
    result[key] = plain(value) && plain(current) ? merge(current, value) : value
  }
  return result
}

// Jodit 会把嵌套数组按下标并进它的默认值，标成 atom 才是整个替换；默认值是 Set 的项（如 wrapNodes.exclude）在 JSON 里只能写成数组。
function atomize(value: unknown, ctor: JoditStatic, fallback: unknown): unknown {
  if (Array.isArray(value)) return fallback instanceof Set ? new Set(value) : ctor.atom(value.map((item) => atomize(item, ctor, undefined)))
  if (plain(value)) return Object.fromEntries(Object.entries(value).map(([key, item]) => [key, atomize(item, ctor, (fallback as Options | undefined)?.[key])]))
  return value
}

// 「保持 HTML 原样」：关掉 Jodit 会改写已有内容的默认行为，每一项都能被应用改回。
function preserve(config: RichTextConfig): Options {
  return {
    cleanHTML: {
      removeEmptyElements: false,
      fillEmptyParagraph: false,
      replaceOldTags: false,
      replaceNBSP: false,
      singleQuotesInFontFamily: false,
      safeLinksTarget: false,
      sandboxIframesInContent: false,
      denyTags: false,
      removeOnError: false,
      removeEventAttributes: false,
      safeJavaScriptLink: false,
      convertUnsafeEmbeds: false,
    },
    beautifyHTML: false,
    iframe: true,
    imageDefaultWidth: null,
    hidePoweredByJodit: true,
    // about 是只介绍 Jodit 的弹窗；wrapNodes 给顶层裸文字套段落，会把「文字 <a> 文字」拆成几段。
    disablePlugins: ['about', 'wrapNodes'],
    history: { timeout: 300 },
    sourceEditorCDNUrlsJS: config.assets.ace,
    beautifyHTMLCDNUrlsJS: config.assets.beautify,
    // 正文样式就是编辑区的全部样式；没给时保留 Jodit 自带的。
    ...(config.contentCss && { iframeStyle: `html,body{margin:0}body{outline:none;cursor:text}\n${config.contentCss}` }),
  }
}

const BUTTONS: Record<string, string> = {
  strike: 'strikethrough',
  textColor: 'brush',
  highlight: 'brush',
  fontSize: 'fontsize',
  clearFormat: 'eraser',
  alignLeft: 'left',
  alignCenter: 'center',
  alignRight: 'right',
  alignJustify: 'justify',
  bullet: 'ul',
  number: 'ol',
}
const BLOCKS: Record<string, [string, string]> = { heading2: ['h2', 'Heading 2'], heading3: ['h3', 'Heading 3'], quote: ['blockquote', 'Quote'], code: ['pre', 'Code'] }
const GROUP_STARTS = new Set(['bold', 'textColor', 'alignLeft', 'bullet', 'link', 'undo'])
export const TARGET_CONTROL = 'kxedTarget'

// 字段的工具名换成 Jodit 控件名；认不出的名字原样交给 Jodit，应用自己的按钮与 Jodit 的其他控件由此可用。
function toolbar(tools: string[] | null, targets: LinkTargets | undefined, ctor: JoditStatic): Options {
  if (tools === null) return targets ? { extraButtons: [TARGET_CONTROL] } : {}
  if (tools.length === 0) return { toolbar: false }
  const buttons: string[] = []
  const blocks: Record<string, string> = { p: 'Paragraph' }
  for (const tool of tools) {
    if (GROUP_STARTS.has(tool) && buttons.length > 0) buttons.push('|')
    const block = BLOCKS[tool]
    if (block) blocks[block[0]] = block[1]
    const button = block ? 'paragraph' : (BUTTONS[tool] ?? tool)
    if (!buttons.includes(button)) buttons.push(button)
    if (tool === 'link' && targets) buttons.push(TARGET_CONTROL)
  }
  if (targets && !buttons.includes(TARGET_CONTROL)) buttons.push(TARGET_CONTROL)
  return {
    // 自适应工具栏在窄屏上换成 Jodit 自己的按钮表，会丢掉字段选定的工具。
    toolbarAdaptive: false,
    buttons,
    ...(buttons.includes('paragraph') && { controls: { paragraph: { list: ctor.atom(blocks) } } }),
  }
}

// 两种预设都要的接线：界面语言、切换按钮由 kxed 渲染、两种模式同高、清单上方不重复计数。
function wiring(config: RichTextConfig, ctor: JoditStatic) {
  return merge(
    {
      // Jodit 默认 -1，正文（iframe 或页内编辑区）因此不在 Tab 顺序里。
      tabIndex: 0,
      language: config.language,
      i18n: dictionary(config.language),
      direction: config.dir,
      height: 480,
      showCharsCounter: false,
      showWordsCounter: false,
      saveModeInStorage: false,
      // Ace 的语法检查要起 blob worker，页面安全策略不放行，worker 文件也没有随包分发。
      // 不开键盘可达选项时 Ace 一直占用 Tab 与 Shift+Tab，键盘离不开代码框。
      sourceEditorNativeOptions: { useWorker: false, enableKeyboardAccessibility: true },
      // 开着时编辑区里的 data: 图片换成 blob: 地址，安全策略不放行，上传后也按原地址找不到它。
      imageProcessor: { replaceDataURIToBlobIdInView: false },
      ...(config.edition.license && { license: config.edition.license }),
    },
    toolbar(config.tools, config.linkTargets, ctor),
  )
}

// 覆盖顺序：接线 -> 组件自带的处理函数 -> 预设 -> 应用与字段的选项。
export function buildOptions(config: RichTextConfig, ctor: JoditStatic, own: Options): Options {
  const preset = config.preset === 'jodit' ? {} : preserve(config)
  const options = merge(merge(merge(wiring(config, ctor), own), preset), atomize(config.options, ctor, ctor.defaultOptions) as Options)
  // 切换按钮只有 kxed 的一个，Jodit 自带的在任何一层配置下都不出现。
  options.removeButtons = ctor.atom([...((options.removeButtons as string[] | undefined) ?? []), 'source'])
  return options
}

declare global {
  interface Window {
    // 应用的脚本在这里设 JSON 表达不了的函数类选项。
    kxedRichTextSetup?: (options: Record<string, unknown>, field: { target: string; element: HTMLElement }) => void
  }
}

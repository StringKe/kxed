# 浏览器 runtime 自建的提示。Layout::document 把每条提示写到 page root 的 data-livecell-<去掉 livecell- 前缀的 key>；应用目录里同一语言的同名 key 优先。
# livecell-notification-close 是默认通知渲染器关闭键的可访问名。

livecell-expired-title = 页面已失效
livecell-expired-message = 页面状态已无法与服务器同步，当前页面不能继续操作。请重新加载页面。
livecell-expired-action = 重新加载
livecell-leave-title = 有未保存的修改
livecell-leave-message = 离开此页后，这些修改将丢失。
livecell-leave-stay = 留在此页
livecell-leave-discard = 离开
livecell-limit-title = 提交内容过多
livecell-limit-message = 这次提交超过了服务器单次可接收的上限，页面上的输入都还在。请减少本次修改的内容，分几次提交。
livecell-limit-dismiss = 知道了
livecell-command-failed-title = 操作没有完成
livecell-command-failed-message = 服务器没有确认这次操作，修改可能没有保存。页面上的输入仍保留，请检查网络后重试。
livecell-command-failed-retry = 重试
livecell-command-failed-dismiss = 关闭
livecell-command-unsent-title = 操作未发出
livecell-command-unsent-message = 页面正在重新连接，这次操作没有发给服务器。页面上的输入仍保留，请稍后重试。
livecell-command-waiting-title = 仍在等待服务器响应
livecell-command-waiting-message = 操作已经发出，服务器还没有确认。页面上的输入仍保留。
livecell-copy-done = 已复制
livecell-copy-failed = 复制失败，请选中文字后手动复制。
livecell-copy-dismiss = 关闭
livecell-notification-close = 关闭通知

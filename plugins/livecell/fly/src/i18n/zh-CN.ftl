## 页面操作

fly-create = 创建
fly-save = 保存
fly-cancel = 取消
fly-edit = 编辑
fly-delete = 删除
fly-more = 更多
fly-try-again = 重试
fly-back-to = 返回{ $resource }
fly-back-up = 返回上一级
fly-clear-filters = 清除筛选
fly-create-heading = 新建{ $resource }
fly-edit-title = 编辑{ $resource }
fly-edit-heading = 编辑 { $record }
fly-view-heading = { $resource }详情
fly-delete-confirm = 确定删除这个{ $resource }吗？
fly-delete-irreversible = 删除后无法恢复。
fly-form-limit = 这次提交超过了服务器单次可接收的上限，页面上的输入都还在。请减少本次修改的内容，例如分几次添加明细行，再提交。

## 通知

fly-created = 已创建{ $resource }
fly-saved = 已保存{ $resource }
fly-deleted = 已删除{ $resource }
fly-action-completed = 操作已完成
fly-action-denied = 你没有使用这项功能的权限，如需使用请联系管理员
fly-operation-denied = 你没有查看或修改这类记录的权限，如需访问请联系管理员

## 页面状态：空态、无权、请求无效与加载失败各用一条文案

fly-list-empty-title = 还没有{ $resource }
fly-list-empty-description = 新增{ $resource }后会显示在这里。
fly-list-empty-readonly-description = 有{ $resource }时会显示在这里。
fly-list-no-match = 没有匹配的{ $resource }
fly-list-no-match-description = 修改或清除筛选条件以查看更多结果。
fly-record-not-found = 记录不存在
fly-record-id-missing = 链接里没有指明要打开的记录，请回到列表重新选择
fly-access-denied = 无访问权限
fly-invalid-request = 这个链接或提交的内容无法处理，请返回上一页重试
fly-load-failed = 加载失败
fly-dashboard-timeout = 加载超时
fly-panel-denied = 无权访问此后台

## 内置数据失败：Resource 权限检查与 SeaORM service

fly-error-created-out-of-scope = 新建的记录不在你可管理的范围内，请检查决定归属的字段后重新提交
fly-error-updated-out-of-scope = 修改后的记录不在你可管理的范围内，请检查决定归属的字段后重新保存
fly-error-record-object = 提交的内容不完整，请刷新页面后重新填写
fly-error-record-id = 这条记录的链接无效，请回到列表重新选择记录
fly-error-search-unavailable = 当前列表不支持搜索，请改用筛选
fly-error-column-unavailable = 当前查询不能使用这一列，请清除这一列的排序或筛选
fly-error-filter-value = 筛选值无效，请修改或清除筛选
fly-error-field-type = 有字段的填写格式不正确，请检查表单后重新提交
fly-error-cursor-value = 翻页链接已失效，请回到第一页
fly-error-cursor-size = 翻页链接过长，无法打开，请回到第一页
fly-error-cursor-query = 筛选或排序已经变化，翻页链接不再适用，请回到第一页
fly-error-owner-not-found = 所属记录不存在，可能已被删除，请刷新后重试
fly-error-related-not-found = 关联记录不存在，可能已被删除，请刷新后重新选择
fly-error-relation-not-found = 关联关系不存在，可能已被解除，请刷新后重试
fly-error-pivot-ambiguous = 这条关联存在重复数据，请联系管理员清理
fly-error-pivot-mismatch = 这条关联已经存在，但附加信息不同，请刷新后修改已有的关联
fly-error-owned-elsewhere = 记录已属于其他所属记录，请先从原所属记录解除
fly-error-relation-scope = 关联与记录的数据范围冲突，请选择同一范围内的记录
fly-error-relation-primary-key = 关联记录的编号不能修改，请撤销对编号的修改
fly-error-relation-not-nullable = 这条记录必须属于一条所属记录，不能只解除关联；要移除它请删除这条记录
fly-error-relation-owner-fixed = 记录的数据范围已固定所属关系，不能解除或转移
fly-error-save-conflict = 保存时与其他修改冲突，请刷新后重新修改并保存
fly-error-save-unconfirmed = 无法确认是否已保存，请先在列表中核对再决定是否重试
fly-error-data-conflict = 操作与现有数据冲突，请刷新后检查重复或已变更的内容再重试
fly-error-database-failed = 操作未完成，数据没有改动，请稍后重试
fly-error-operation-unconfirmed = 操作可能已经生效，请先核对结果再决定是否重试
fly-error-operation-failed = 操作失败，请稍后重试

## 账户

fly-account-invalid-credentials = 用户名或密码错误
fly-account-denied = 当前登录状态不能执行这项账户操作，请重新登录
fly-account-signed-out = 登录状态已失效，账户可能已被删除或停用，或已在别处退出，请重新登录
fly-account-challenge-invalid = 验证已过期或账户状态已变化，请重新登录
fly-account-not-found = 账户不存在，可能已被删除
fly-account-not-member = 这个账户不是该租户的成员
fly-account-csrf-rejected = 页面已过期，请刷新页面后重新提交
fly-account-conflict = 账户已变更，请刷新后重试
fly-account-username-taken = 用户名已被占用
fly-account-password-rejected = 新密码至少需要 12 个字符，请换一个更长的密码
fly-account-invalid-name = 名称不能为空，最多 80 个字符，请删除换行、制表符等无法显示的特殊字符
fly-account-rate-limited = 尝试次数过多，请稍后再试
fly-account-unavailable = 账户服务暂不可用
fly-account-referenced = 还有其他记录引用这个账户，请先删除这些记录
fly-account-wrong-database = 操作未能完成，系统配置有误，请联系管理员

## 账户页

fly-account-sign-in = 登录
fly-account-username = 用户名
fly-account-password = 密码
fly-account-remember = 记住我
fly-account-verify-title = 验证身份
fly-account-verify = 验证
fly-account-continue-signing-in = 继续登录
fly-account-code-or-recovery = 验证码或恢复码
fly-account-code = 验证码
fly-account-title = 账户
fly-account-profile = 个人资料
fly-account-display-name = 显示名称
fly-account-save-profile = 保存资料
fly-account-profile-saved = 资料已保存
fly-account-password-changed = 密码已修改，请用新密码登录
fly-account-totp-enabled = 验证器已启用，请重新登录并输入验证器中的验证码
fly-account-totp-disabled = 验证器已停用，请重新登录
fly-account-signed-out-by-you = 已退出登录
fly-account-change-password = 修改密码
fly-account-current-password = 当前密码
fly-account-new-password = 新密码
fly-account-confirm-password = 确认新密码
fly-account-password-mismatch = 两次输入的新密码不一致
fly-account-two-factor = 两步验证
fly-account-totp-start = 设置验证器
fly-account-totp-enable = 启用验证器
fly-account-totp-disable = 停用验证器
fly-account-totp-instructions = 把这个密钥添加到验证器 App，保存好下面的恢复码，再启用验证器。
fly-account-recovery-codes = 恢复码
fly-account-totp-confirm = 我已保存恢复码，启用验证器
fly-account-current-tenant = 当前租户：{ $tenant }
fly-account-switch-tenant = 切换到 { $tenant }
fly-account-switch-tenant-title = 切换租户
fly-account-tenants = 租户
fly-account-all-tenants = 查看全部租户
fly-account-search-tenants = 搜索租户
fly-account-tenant-name-or-id = 租户名称或 ID
fly-account-tenants-capped = 只列出前 { $count } 个租户，其余的请搜索。
fly-account-no-tenant-match = 没有符合搜索的租户。
fly-account-clear-search = 清除搜索
fly-account-session = 登录会话
fly-account-sign-out = 退出登录
fly-account-back-to-panel = 返回后台
fly-account-field-required = 此项不能为空
fly-account-field-too-long = 内容超出长度上限
fly-account-request-failed = 账户操作未完成
fly-account-form-too-large = 提交的内容超过了服务器可接收的上限，请缩短输入后重新提交
fly-account-form-rejected = 提交的表单无法处理，请刷新页面后重新填写
fly-account-sign-in-again = 重新登录
fly-account-reload = 刷新页面
fly-account-return = 返回账户页
fly-account-go-back = 请返回上一页后重试

## 内置账户页与成员页

fly-accounts-label = 账户
fly-accounts-plural-label = 账户
fly-accounts-username = 用户名
fly-accounts-username-hint = 用于登录，按小写保存
fly-accounts-display-name = 显示名
fly-accounts-display-name-hint = 在后台显示；留空时显示用户名
fly-accounts-password = 密码
fly-accounts-new-password = 新密码
fly-accounts-password-hint = 请通过其他渠道告诉用户，用户可以在账户页自行修改
fly-accounts-status = 状态
fly-accounts-active = 正常
fly-accounts-disabled = 已停用
fly-accounts-two-factor = 两步验证
fly-accounts-two-factor-on = 已启用
fly-accounts-two-factor-off = 未启用
fly-accounts-search = 按用户名开头搜索
fly-accounts-disable = 停用
fly-accounts-disable-heading = 停用这个账户？
fly-accounts-disable-description = 账户不能再登录，在所有租户里的会话都会在下一次校验时失效。成员关系与数据保留。
fly-accounts-enable = 启用
fly-accounts-enable-heading = 让这个账户重新可以登录？
fly-accounts-enable-description = 停用前的会话不会恢复。
fly-accounts-reset-password = 重置密码
fly-accounts-reset-password-heading = 设置新密码
fly-accounts-reset-password-description = 不需要当前密码。这个账户的会话会在下一次校验时失效。
fly-members-label = 成员
fly-members-plural-label = 成员
fly-members-role = 角色
fly-members-role-hint = 角色决定这个成员在租户里能做什么
fly-members-username-hint = 账户需要已经存在，可以在账户页或用 fly user create 开户
fly-members-change-role = 改角色
fly-members-change-role-heading = 修改这个成员的角色
fly-members-change-role-description = 新角色在这个成员的下一次操作时生效。
fly-members-remove = 移出
fly-members-remove-heading = 把这个成员移出租户？
fly-members-remove-description = 这个成员在本租户的会话会在下一次校验时失效。账户本身和它在其他租户的成员关系保留。
fly-members-unknown-user = 没有这个用户名的账户
fly-members-already-member = 这个账户已是本租户成员，请改它的角色

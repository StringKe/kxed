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
fly-edit-heading = 编辑{ $record }
fly-view-heading = { $resource }详情
fly-delete-confirm = 确定删除这条{ $resource }吗？
fly-delete-irreversible = 删除后无法恢复。
fly-leave-unsaved-title = 有未保存的修改
fly-leave-unsaved = 离开此页后，这些修改将丢失。
fly-leave-stay = 留在此页
fly-leave-discard = 离开

## 通知

fly-created = 已创建{ $resource }
fly-saved = 已保存{ $resource }
fly-deleted = 已删除{ $resource }
fly-action-completed = 操作已完成
fly-action-denied = 无权执行此操作
fly-operation-denied = 无权执行此操作

## 页面状态：空态、无权、请求无效与加载失败各用一条文案

fly-list-empty-title = 还没有{ $resource }
fly-list-empty-description = 新增{ $resource }后会显示在这里。
fly-list-no-match = 没有匹配的{ $resource }
fly-list-no-match-description = 修改或清除筛选条件以查看更多结果。
fly-record-not-found = 记录不存在
fly-record-id-missing = 缺少记录 id
fly-access-denied = 无访问权限
fly-invalid-request = 请求无效
fly-load-failed = 加载失败
fly-panel-denied = 无权访问此后台

## 内置数据失败：Resource 权限检查与 SeaORM service

fly-error-created-out-of-scope = 新建的记录超出了允许的范围
fly-error-updated-out-of-scope = 修改后的记录超出了允许的范围
fly-error-record-object = 提交的数据不是一条记录
fly-error-record-id = 记录 id 无效
fly-error-search-unavailable = 当前列表不支持搜索
fly-error-column-unavailable = 当前查询不能使用这一列
fly-error-filter-value = 筛选值无效
fly-error-field-type = 有字段的值类型不正确
fly-error-cursor-value = 分页游标的值无效
fly-error-cursor-size = 分页游标超出支持的长度
fly-error-cursor-query = 分页游标与当前查询不匹配
fly-error-owner-not-found = 所属记录不存在
fly-error-related-not-found = 关联记录不存在
fly-error-relation-not-found = 关联关系不存在
fly-error-pivot-ambiguous = 有多条中间记录匹配这条关联
fly-error-pivot-mismatch = 关联已存在，但中间字段的值不同
fly-error-owned-elsewhere = 记录已属于其他所属记录
fly-error-relation-scope = 关联与记录的数据范围冲突
fly-error-relation-primary-key = 关联不能修改主键
fly-error-relation-not-nullable = 关联外键不允许为空
fly-error-relation-owner-fixed = 记录的数据范围已固定所属关系
fly-error-save-conflict = 保存时与其他修改冲突，请重试。
fly-error-save-unconfirmed = 无法确认是否已保存，请先在列表中核对再重试。
fly-error-data-conflict = 操作与现有数据冲突
fly-error-database-failed = 数据库操作失败
fly-error-operation-unconfirmed = 操作可能已经生效，请先核对结果再重试。
fly-error-operation-failed = 操作失败

## 账户

fly-account-invalid-credentials = 用户名或密码错误
fly-account-denied = 无权访问此账户
fly-account-conflict = 账户已变更，请刷新后重试
fly-account-username-taken = 用户名已被占用
fly-account-password-rejected = 密码长度不符合要求
fly-account-invalid-name = 名称为空、过长或含有控制字符与不显示的字符
fly-account-rate-limited = 尝试次数过多，请稍后再试
fly-account-unavailable = 账户服务暂不可用
fly-account-referenced = 还有其他记录引用这个账户，请先删除这些记录
fly-account-wrong-database = 事务不在账户表所在的库上

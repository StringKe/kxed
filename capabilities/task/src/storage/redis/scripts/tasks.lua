local function same_admission(old, record)
    return old.type_hash == record.type_hash and old.fingerprint == record.fingerprint
        and old.idempotency == record.idempotency
end

local function graph_closure(record, status, expires, by)
    if not record.graph then return nil end
    local key = graph_key(record.graph)
    local graph = load(key)
    if not graph or graph.closed then fail('CORRUPT') end
    if status == 6 and (graph.phase == 0 or redis.call('ZCARD', key .. ':pending') ~= 0
        or (graph.mode == 2 and graph.phase ~= 2)) then fail('INVALID') end
    graph.closed, graph.expires = true, expires
    return graph, stamp(key, by)
end

local function close_graph(record, graph, audit)
    if not graph then return end
    save_stamped(graph_key(record.graph), graph, audit)
    redis.call('ZADD', base .. ':expires', tonumber(graph.expires), 'graph:' .. record.graph)
end

-- 只读校验：同 ID 或同幂等键存在可见记录时返回它（内容不符则报冲突），同时返回同 ID 的已过期原记录。
local function admitted(record)
    local by_id = load(task_key(record.id))
    local old_id = record.idempotency ~= '' and redis.call('HGET', base .. ':idempotency', record.idempotency)
    local by_key = old_id and load(task_key(old_id)) or nil
    if old_id and not by_key then fail('CORRUPT') end
    local present_id = by_id and visible(by_id)
    local present_key = by_key and visible(by_key)
    if present_id and present_key and by_id.id ~= by_key.id then fail('CONFLICT') end
    local existing = present_id and by_id or present_key and by_key
    if existing and not same_admission(existing, record) then fail('CONFLICT') end
    return existing, by_id
end

-- Replace：持有者还没开始（Scheduled 或 Queued）时按取消命令的写法取消它；图 child 随 root 处理，不单独替换。
local function replace_pending(holder, record, result)
    local expires = add(now_text, tostring(record.unique_replace))
    local graph, graph_audit = graph_closure(holder, 8, expires, record.cb)
    settle(holder, 8, result, expires, stamp(task_key(holder.id), record.cb))
    close_graph(holder, graph, graph_audit)
end

local function admit_one(record, input, cancelled)
    local existing, by_id = admitted(record)
    if existing then return existing.id end
    local holder = unique_holder(record)
    if holder then
        if not (record.unique_replace and holder.state <= 1 and not holder.parent) then return holder.id end
        replace_pending(holder, record, cancelled)
    end
    if record.unique_period then record.unique_until = add(now_text, tostring(record.unique_period)) end
    record.unique_period, record.unique_replace = nil, nil
    if by_id then delete_task(by_id) end
    if record.unique then redis.call('HSET', base .. ':unique', record.unique, record.id) end
    -- 同幂等键重提时将索引指向新记录，已过期的原记录保留至 prune 宽限期结束；立即任务的 due 截断至不晚于服务器时钟。
    if not record.scheduled and less(now_text, record.due) then record.due = now_text end
    insert_task(record, input)
    return record.id
end

-- 输入之后的参数为 UniqueConflict::Replace 取消待执行持有者时写入的结果字节，非替换接纳传空串。
if op == 'admit' then return admit_one(request.record, ARGV[3], ARGV[4]) end

-- 脚本报错不会回滚已执行的写入：先逐条只读校验全部冲突与损坏条件，全部通过后再逐条写入。
if op == 'admit_all' then
    local ids, keys = {}, {}
    for _, record in ipairs(request.records) do
        admitted(record)
        unique_holder(record)
        local earlier = ids[record.id] or (record.idempotency ~= '' and keys[record.idempotency])
        if earlier and not same_admission(earlier, record) then fail('CONFLICT') end
        ids[record.id] = record
        if record.idempotency ~= '' then keys[record.idempotency] = record end
    end
    local admitted_ids = {}
    local count = #request.records
    for index, record in ipairs(request.records) do
        table.insert(admitted_ids, admit_one(record, ARGV[index + 2], ARGV[count + index + 2]))
    end
    return admitted_ids
end

if op == 'get' or op == 'inspect' then
    local record = load(task_key(request.id))
    if not record then return {'absent'} end
    local expires = expired_at(record)
    if expires then return {'expired', expires} end
    return {'found', task_reply(record, op == 'get')}
end

if op == 'cancel' then
    local record = load(task_key(request.id))
    if not record or not visible(record) then return false end
    effective(record)
    if record.state >= 6 then return {record.state, woken_corrupt} end
    -- 批量取消只动还没被领取的记录；图 child 由 root 的结算关闭。
    if request.pending and (record.state > 1 or record.parent) then return {record.state, woken_corrupt} end
    local expires = add(now_text, request.retention)
    local graph, graph_audit = graph_closure(record, 8, expires, request.by)
    settle(record, 8, ARGV[3], expires, stamp(task_key(record.id), request.by))
    close_graph(record, graph, graph_audit)
    return {8, woken_corrupt}
end

if op == 'census' then
    local counts = {}
    local types = redis.call('HGETALL', base .. ':types')
    for index = 1, #types, 2 do
        local pending = 0
        for _, priority in ipairs({-1, 0, 1}) do
            pending = pending + redis.call('ZCARD', base .. ':ready:' .. types[index] .. ':' .. priority)
        end
        if pending > 0 then table.insert(counts, {types[index + 1], pending, types[index]}) end
    end
    return counts
end

-- 按排名分页统计单个 ready 集合的未结束状态分布（前 6 桶对应 6 种未结束状态，第 7 桶为已到期可领取的 Scheduled 条数）。
if op == 'census_states' then
    local counts = {0, 0, 0, 0, 0, 0, 0}
    local horizon = string.format('%.0f', math.max(now + (request.due_skew or 0), 0))
    local key = base .. ':ready:' .. request.declaration .. ':' .. tostring(request.priority)
    local ids = redis.call('ZRANGE', key, request.start, request.start + request.count - 1)
    for _, id in ipairs(ids) do
        local record = load(task_key(id))
        if record and record.state < 6 then
            counts[record.state + 1] = counts[record.state + 1] + 1
            if record.state == 0 and not less(horizon, record.due) then counts[7] = counts[7] + 1 end
        end
    end
    return {counts, #ids}
end

-- 与 census_states 同样按排名分页，列出 Scheduled 与 Queued、不是图 child 的记录 id，供批量取消挑候选。
if op == 'pending' then
    local found = {}
    local key = base .. ':ready:' .. request.declaration .. ':' .. tostring(request.priority)
    local ids = redis.call('ZRANGE', key, request.start, request.start + request.count - 1)
    for _, id in ipairs(ids) do
        local record = load(task_key(id))
        if record and record.state < 2 and not record.parent then table.insert(found, id) end
    end
    return {found, #ids}
end

-- 按排名分页列出输入首字节不在 readable 集合内的未结束记录；优先读取元数据中的 input_format，缺失时回退读取输入首字节。
if op == 'foreign_formats' then
    local readable, found = {}, {}
    for _, format in ipairs(request.readable) do readable[format] = true end
    local key = base .. ':ready:' .. request.declaration .. ':' .. tostring(request.priority)
    local ids = redis.call('ZRANGE', key, request.start, request.start + request.count - 1)
    for _, id in ipairs(ids) do
        local record = load(task_key(id))
        if record and record.state < 6 then
            local format = record.input_format
                or string.byte(redis.call('HGET', task_key(id), 'i') or '', 1)
            if format and not readable[format] then table.insert(found, {id, record.state, format}) end
        end
    end
    return {found, #ids}
end

-- 与 census_states 同样按排名分页，列出未结束记录的 id，供启动扫描逐条读回输入。
if op == 'unfinished' then
    local found = {}
    local key = base .. ':ready:' .. request.declaration .. ':' .. tostring(request.priority)
    local ids = redis.call('ZRANGE', key, request.start, request.start + request.count - 1)
    for _, id in ipairs(ids) do
        local record = load(task_key(id))
        if record and record.state < 6 then table.insert(found, id) end
    end
    return {found, #ids}
end

local record = leased(request.lease)
if not record then return false end

if op == 'observe' then
    return {task_reply(record, true), record.lease_until - now}
end

if op == 'renew' then
    local holds = exclusive_holder(record) == record.id
    record.lease_until = now + request.duration
    if holds then exclusive_hold(record) end
    if record.slots then redis.call('ZADD', base .. ':slots:' .. record.slots, record.lease_until, record.id) end
    save(task_key(record.id), record)
    queued(record)
    if record.parent then redis.call('ZADD', graph_key(record.parent) .. ':active', record.lease_until, record.id) end
    return true
end

if op == 'checkpoint' then
    -- 同租约内按 (attempt, sequence) 单调非减校验以拒绝乱序滞后写入；相同序号视为幂等重发，切换租约后重新起算。
    local sequence = request.sequence or 0
    if record.cp_generation == record.generation and (request.attempt < record.cp_attempt
        or sequence < (record.cp_sequence or 0)) then return false end
    local audit = stamp(task_key(record.id), record.cb)
    record.due, record.state = request.due, request.state
    record.cp_generation, record.cp_attempt, record.cp_sequence = record.generation, request.attempt, sequence
    record.input_format = string.byte(ARGV[3], 1)
    redis.call('HSET', task_key(record.id), 'm', cjson.encode(record), 'i', ARGV[3], 'a', audit)
    queued(record)
    return true
end

if op == 'unexplained' then
    record.unexplained = (record.unexplained or 0) + 1
    save(task_key(record.id), record)
    return record.unexplained
end

if op == 'release' then
    local audit = stamp(task_key(record.id), request.by)
    exclusive_release(record)
    slot_release(record)
    if record.state ~= 0 then record.state = 1 end
    record.owner, record.lease_until = '', 0
    save_stamped(task_key(record.id), record, audit)
    queued(record)
    if record.parent then
        redis.call('ZREM', graph_key(record.parent) .. ':active', record.id)
        wake(record.parent)
    end
    return {true, woken_corrupt}
end

if op == 'finish' then
    local expires = add(now_text, request.retention)
    local graph, graph_audit = graph_closure(record, request.state, expires, record.cb)
    settle(record, request.state, ARGV[3], expires, stamp(task_key(record.id), record.cb))
    close_graph(record, graph, graph_audit)
    -- .then、.catch 与 failed 钩子的后继和终态同一脚本写入；它们是新 id、不带幂等键，按立即任务入队。
    for index, follower in ipairs(request.followers or {}) do
        if less(now_text, follower.due) then follower.due = now_text end
        insert_task(follower, ARGV[3 + index])
    end
    return {true, woken_corrupt}
end

fail('INVALID')

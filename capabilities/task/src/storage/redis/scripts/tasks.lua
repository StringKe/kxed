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

-- 只读：同 id 或同幂等键已有可见记录时返回它（接纳不同则冲突），另返回同 id 的旧记录。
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

local function admit_one(record, input)
    local existing, by_id = admitted(record)
    if existing then return existing.id end
    local holder = unique_holder(record)
    if holder then return holder end
    if by_id then delete_task(by_id) end
    if record.unique then redis.call('HSET', base .. ':unique', record.unique, record.id) end
    -- 同键重提只把幂等键改指新记录；旧记录留到 prune 的宽限期结束，读方在此之前看到 expired 而不是 absent。
    -- 领取按服务器时钟判断到期；立即任务的 due 不晚于服务器时钟，接纳后的唤醒领取才读得到它。
    if not record.scheduled and less(now_text, record.due) then record.due = now_text end
    insert_task(record, input)
    return record.id
end

if op == 'admit' then return admit_one(request.record, ARGV[3]) end

-- 脚本出错不回滚已写的键：先逐条只读核对全部会失败的情形（含唯一键持有者损坏、批内同 id 或同幂等键而接纳不同），
-- 都通过才逐条写入。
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
    for index, record in ipairs(request.records) do
        table.insert(admitted_ids, admit_one(record, ARGV[index + 2]))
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

-- 按排名分页读一个 ready 集合的记录状态：每次调用只读一页，大积压不会长时间占住 Redis 的单线程。
if op == 'census_states' then
    local counts = {0, 0, 0, 0, 0, 0}
    local key = base .. ':ready:' .. request.declaration .. ':' .. tostring(request.priority)
    local ids = redis.call('ZRANGE', key, request.start, request.start + request.count - 1)
    for _, id in ipairs(ids) do
        local record = load(task_key(id))
        if record and record.state < 6 then counts[record.state + 1] = counts[record.state + 1] + 1 end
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

-- 与 census_states 同样按排名分页，列出输入首字节不在 readable 里的未结束记录：{id, 状态码, 格式号}。
-- 首字节取写入输入时记下的 input_format；不写它的旧 binary 接纳的记录没有这个字段，才读整个输入。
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
    -- 已写出的旧检查点可能晚于同租约的新检查点到达。同一 attempt 的 begin 与 interrupt 只能靠写序号区分先后，
    -- attempt 或序号倒退的写入不再生效，换租约后重新计；序号相同是同一检查点的重发。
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

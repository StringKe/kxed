if op == 'quarantine' then
    local ok, record = pcall(cjson.decode, redis.call('HGET', task_key(request.id), 'm') or '')
    if ok and type(record) == 'table' and type(record.type_hash) == 'string' then
        redis.call('ZREM', ready_key(record), request.id)
    end
    quarantine('task:' .. request.id)
    return 1
end

-- 优先级码升序即领取顺序：先扫完全部声明的高优先级集合，再扫 Normal 与 Low。
local levels = {-1, 0, 1}
local claimed, stats, isolated, skipped = {}, {}, {}, {}
local level, index, offset, scanned = request.level, request.index, request.offset, 0
-- 测试时钟只搬移 due 的判定：队列按 max(due, lease_until) 索引，上界取偏移后的较大者，逐条再按 due 与租约各自判定。
local due_skew = request.due_skew or 0

local function available(record)
    if not record.parent then return true end
    local key = graph_key(record.parent)
    local state = stats[record.parent]
    if not state then
        local graph = parent(record)
        if graph.closed then return false end
        local root = load(task_key(graph.root_id))
        if not root or root.incarnation ~= graph.root_incarnation or root.state >= 6 then fail('CORRUPT') end
        local pending = redis.call('ZRANGE', key .. ':pending', 0, 0, 'WITHSCORES')
        state = {
            active = redis.call('ZCOUNT', key .. ':active', '(' .. tostring(now), '+inf'),
            first = tonumber(pending[2]), max = graph.max_in_flight, window = graph.reorder_window
        }
        stats[record.parent] = state
    end
    if not state.first then fail('CORRUPT') end
    return state.active < state.max and record.ordinal < state.first + state.window
end

-- 声明级限额按 `group` 共用：主名与别名一份计数；`rooms` 是本次脚本里还能领几条，首次用到时按存储读数算出。
local limits, rooms = request.limits or {}, {}

local function room(declaration)
    local limit = limits[declaration]
    if not limit then return 1 end
    if rooms[limit.group] then return rooms[limit.group] end
    local left = math.huge
    if limit.slots then
        local key = base .. ':slots:' .. limit.group
        redis.call('ZREMRANGEBYSCORE', key, '-inf', now)
        left = math.min(left, limit.slots - redis.call('ZCARD', key))
    end
    if limit.rate then
        local window = redis.call('HMGET', base .. ':rate:' .. limit.group, 'until', 'count')
        local used = 0
        if tonumber(window[1]) and tonumber(window[1]) > now then used = tonumber(window[2]) or 0 end
        left = math.min(left, limit.rate - used)
    end
    rooms[limit.group] = left
    return left
end

-- 写在领取分支里、保存记录之前：名额集合记租约到期时刻，限速窗口到期后整个计数键随之过期。
local function take(declaration, record)
    local limit = limits[declaration]
    if not limit then return end
    rooms[limit.group] = room(declaration) - 1
    if limit.slots then
        record.slots = limit.group
        redis.call('ZADD', base .. ':slots:' .. limit.group, record.lease_until, record.id)
    end
    if limit.rate then
        local key = base .. ':rate:' .. limit.group
        local ends = tonumber(redis.call('HGET', key, 'until'))
        if ends and ends > now then
            redis.call('HINCRBY', key, 'count', 1)
        else
            ends = now + limit.window
            redis.call('HSET', key, 'until', string.format('%.0f', ends), 'count', 1)
        end
        redis.call('PEXPIREAT', key, string.format('%.0f', ends))
    end
end

-- 只读判定放在 pcall 内：判定中的任何错误都只归于这条候选并将其隔离，已写入的租约不会因后续记录损坏而丢失回复。
local function inspect(declaration, id)
    local record = load(task_key(id))
    if not record or record.type_hash ~= declaration or not tonumber(record.due)
        or type(record.state) ~= 'number' or type(record.lease_until) ~= 'number' then fail('CORRUPT') end
    local graph = parent(record)
    if record.state >= 6 or (graph and graph.closed) then return record, 'drop' end
    if (record.priority or 0) ~= levels[level] then return record, 'move' end
    if tonumber(record.due) > now + due_skew or record.lease_until > now then return record, 'wait' end
    if not available(record) then return record, 'park' end
    if type(record.generation) ~= 'string' or not string.match(record.generation, '^%d+$') then fail('CORRUPT') end
    -- 互斥键被别的记录占用：缺省留在队列里等它让出；Skip 的记录照常写租约领出，由调用方结算为取消。
    local action, holder = 'claim', exclusive_holder(record)
    if holder and holder ~= record.id then
        if not record.exclusive_skip then return record, 'wait' end
        action = 'skip'
    end
    return record, action, stamp(task_key(id), request.by), add(record.generation, '1')
end

while level <= #levels and scanned < 128 and #claimed < request.limit do
    local declaration = request.declarations[index]
    local queue = base .. ':ready:' .. declaration .. ':' .. tostring(levels[level])
    local page_size = math.min(64, 128 - scanned)
    -- 限额已满的声明这一轮不翻它的队列，记录留在原位等名额或下一个窗口，不计 attempt。
    local exhausted = room(declaration) <= 0
    local ids = {}
    if not exhausted then ids = redis.call('ZRANGEBYSCORE', queue, '-inf', now + math.max(due_skew, 0), 'LIMIT', offset, page_size) end
    scanned = scanned + 1
    local examined = 0
    for _, id in ipairs(ids) do
        if scanned >= 128 or #claimed >= request.limit or room(declaration) <= 0 then break end
        scanned, examined = scanned + 1, examined + 1
        local ok, record, action, audit, generation = pcall(inspect, declaration, id)
        if not ok then
            redis.call('ZREM', queue, id)
            quarantine('task:' .. id)
            table.insert(isolated, id)
        elseif action == 'drop' then
            redis.call('ZREM', queue, id)
        elseif action == 'move' then
            redis.call('ZREM', queue, id)
            queued(record)
        elseif action == 'park' then
            redis.call('ZREM', queue, id)
            redis.call('ZADD', graph_key(record.parent) .. ':parked', record.ordinal, id)
        elseif action == 'claim' or action == 'skip' then
            record.generation = generation
            record.owner, record.lease_until = request.owner, now + request.duration
            if record.state < 2 then record.state = 2 end
            if action == 'claim' then take(declaration, record) end
            save_stamped(task_key(id), record, audit)
            queued(record)
            if record.parent then
                stats[record.parent].active = stats[record.parent].active + 1
                redis.call('ZADD', graph_key(record.parent) .. ':active', record.lease_until, id)
                redis.call('ZREM', graph_key(record.parent) .. ':parked', id)
            end
            if action == 'claim' then exclusive_hold(record) else table.insert(skipped, id) end
            table.insert(claimed, {id, task_reply(record, true)})
        else
            offset = offset + 1
        end
    end
    if exhausted or (examined == #ids and #ids < page_size) then
        index, offset = index + 1, 0
        if index > #request.declarations then level, index = level + 1, 1 end
    end
end

return {claimed, level, index, offset, isolated, skipped}

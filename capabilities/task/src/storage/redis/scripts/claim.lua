if op == 'quarantine' then
    local ok, record = pcall(cjson.decode, redis.call('HGET', task_key(request.id), 'm') or '')
    if ok and type(record) == 'table' and type(record.type_hash) == 'string' then
        redis.call('ZREM', base .. ':ready:' .. record.type_hash, request.id)
    end
    quarantine('task:' .. request.id)
    return 1
end

local claimed, stats, isolated = {}, {}, {}
local index, offset, scanned = request.index, request.offset, 0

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

-- 只读判定放在 pcall 内：损坏在任何写入之前暴露，已写入的租约不会因后续记录损坏而丢失回复。
local function inspect(declaration, id)
    local record = load(task_key(id))
    if not record or record.type_hash ~= declaration or not tonumber(record.due)
        or type(record.state) ~= 'number' or type(record.lease_until) ~= 'number' then fail('CORRUPT') end
    local graph = parent(record)
    if record.state >= 6 or (graph and graph.closed) then return record, 'drop' end
    if tonumber(record.due) > now or record.lease_until > now then return record, 'wait' end
    if not available(record) then return record, 'park' end
    if type(record.generation) ~= 'string' or not string.match(record.generation, '^%d+$') then fail('CORRUPT') end
    return record, 'claim', stamp(task_key(id), request.by), add(record.generation, '1')
end

while index <= #request.declarations and scanned < 128 and #claimed < request.limit do
    local declaration = request.declarations[index]
    local queue = base .. ':ready:' .. declaration
    local page_size = math.min(64, 128 - scanned)
    local ids = redis.call('ZRANGEBYSCORE', queue, '-inf', now, 'LIMIT', offset, page_size)
    scanned = scanned + 1
    local examined = 0
    for _, id in ipairs(ids) do
        if scanned >= 128 or #claimed >= request.limit then break end
        scanned, examined = scanned + 1, examined + 1
        local ok, record, action, audit, generation = pcall(inspect, declaration, id)
        if not ok then
            if not corrupted(record) then error(record) end
            redis.call('ZREM', queue, id)
            quarantine('task:' .. id)
            table.insert(isolated, id)
        elseif action == 'drop' then
            redis.call('ZREM', queue, id)
        elseif action == 'park' then
            redis.call('ZREM', queue, id)
            redis.call('ZADD', graph_key(record.parent) .. ':parked', record.ordinal, id)
        elseif action == 'claim' then
            record.generation = generation
            record.owner, record.lease_until = request.owner, now + request.duration
            if record.state < 2 then record.state = 2 end
            save_stamped(task_key(id), record, audit)
            queued(record)
            if record.parent then
                stats[record.parent].active = stats[record.parent].active + 1
                redis.call('ZADD', graph_key(record.parent) .. ':active', record.lease_until, id)
                redis.call('ZREM', graph_key(record.parent) .. ':parked', id)
            end
            table.insert(claimed, {id, task_reply(record, true)})
        else
            offset = offset + 1
        end
    end
    if examined == #ids and #ids < page_size then index, offset = index + 1, 0 end
end

return {claimed, index, offset, isolated}

local claimed, stats = {}, {}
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
        local record = load(task_key(id))
        if not record or record.type_hash ~= declaration then fail('CORRUPT') end
        local graph = parent(record)
        if record.state >= 6 or (graph and graph.closed) then
            redis.call('ZREM', queue, id)
        elseif tonumber(record.due) <= now and record.lease_until <= now and available(record) then
            local audit = stamp(task_key(id), request.by)
            record.generation = add(record.generation, '1')
            record.owner, record.lease_until = request.owner, now + request.duration
            if record.state < 2 then record.state = 2 end
            save_stamped(task_key(id), record, audit)
            queued(record)
            if record.parent then
                stats[record.parent].active = stats[record.parent].active + 1
                redis.call('ZADD', graph_key(record.parent) .. ':active', record.lease_until, id)
            end
            table.insert(claimed, task_reply(record, true))
        else
            offset = offset + 1
        end
    end
    if examined == #ids and #ids < page_size then index, offset = index + 1, 0 end
end

return {claimed, index, offset}

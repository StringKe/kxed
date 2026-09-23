local removed, scanned = 0, 0

local function prune_graph(id, graph)
    local key = graph_key(id)
    if not graph.closed then fail('CORRUPT') end
    if less(now_text, graph.expires) then return end
    local ids = redis.call('ZRANGE', key .. ':children', 0, request.limit - removed - 1)
    for _, child_id in ipairs(ids) do
        local child = load(task_key(child_id))
        if not child or child.parent ~= id then fail('CORRUPT') end
        local result = effective(child)
        if not less(now_text, child.expires) then
            delete_task(child)
        else
            unlink_child(child)
            child.parent, child.ordinal, child.child_key, child.initial_digest = nil, nil, nil, nil
            redis.call('HSET', task_key(child.id), 'm', cjson.encode(child), 'r', result)
            queued(child)
        end
        removed = removed + 1
    end
    if removed < request.limit and redis.call('ZCARD', key .. ':children') == 0 then
        redis.call('DEL', key, key .. ':children', key .. ':pending', key .. ':active', key .. ':keys')
        redis.call('ZREM', base .. ':expires', 'graph:' .. id)
        removed = removed + 1
    end
end

while removed < request.limit and scanned < 128 do
    local entries = redis.call('ZRANGEBYSCORE', base .. ':expires', '-inf', now, 'LIMIT', 0, 1)
    if #entries == 0 then break end
    local entry = entries[1]
    local kind, id = string.match(entry, '^([^:]+):(.+)$')
    scanned = scanned + 1
    if kind == 'task' then
        local record = load(task_key(id))
        if not record then fail('CORRUPT') end
        if pinned(record) then
            local graph = parent(record)
            redis.call('ZADD', base .. ':expires', graph.closed and tonumber(graph.expires) or now + 1000, entry)
        elseif less(now_text, record.expires) then
            redis.call('ZADD', base .. ':expires', tonumber(record.expires), entry)
        else
            delete_task(record)
            removed = removed + 1
        end
    elseif kind == 'graph' then
        local graph = load(graph_key(id))
        if not graph then fail('CORRUPT') end
        prune_graph(id, graph)
    elseif kind == 'cron' then
        local key = base .. ':cron:' .. id
        local record = load(key)
        if not record or record.state == 0 then fail('CORRUPT') end
        redis.call('DEL', key)
        redis.call('ZREM', base .. ':expires', entry)
        removed = removed + 1
    else
        fail('CORRUPT')
    end
end

return removed

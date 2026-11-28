local removed, scanned = 0, 0
-- `:expires` 的分数始终是过期时刻，只取 `expires + grace` 已到的条目；宽限期内的终态记录只是读成 expired。
local horizon = now - tonumber(request.grace)

local function deletable(expires)
    return not less(now_text, add(expires, request.grace))
end

local function prune_graph(id, graph)
    local key = graph_key(id)
    if not graph.closed then fail('CORRUPT') end
    if not deletable(graph.expires) then
        redis.call('ZADD', base .. ':expires', tonumber(graph.expires), 'graph:' .. id)
        return
    end
    local ids = redis.call('ZRANGE', key .. ':children', 0, request.limit - removed - 1)
    for _, child_id in ipairs(ids) do
        local child = load(task_key(child_id))
        if not child or child.parent ~= id then fail('CORRUPT') end
        local result = effective(child)
        if deletable(child.expires) then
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
        redis.call('DEL', key, key .. ':children', key .. ':pending', key .. ':active', key .. ':parked', key .. ':keys')
        redis.call('ZREM', base .. ':expires', 'graph:' .. id)
        removed = removed + 1
    end
end

local function expiring(record)
    if not record or type(record.expires) ~= 'string' or not string.match(record.expires, '^%d+$') then
        fail('CORRUPT')
    end
    return record
end

local function prune_entry(entry)
    local kind, id = string.match(entry, '^([^:]+):(.+)$')
    if kind == 'task' then
        local record = expiring(load(task_key(id)))
        if pinned(record) then
            local graph = parent(record)
            redis.call('ZADD', base .. ':expires', graph.closed and tonumber(graph.expires) or horizon + 1000, entry)
        elseif not deletable(record.expires) then
            redis.call('ZADD', base .. ':expires', tonumber(record.expires), entry)
        else
            delete_task(record)
            removed = removed + 1
        end
    elseif kind == 'graph' then
        prune_graph(id, expiring(load(graph_key(id))))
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

-- 队首条目损坏时移入隔离集合，否则它会一直停在队首，挡住后面所有到期条目的清理。
local isolated = {}
while removed < request.limit and scanned < 128 do
    local entries = redis.call('ZRANGEBYSCORE', base .. ':expires', '-inf', horizon, 'LIMIT', 0, 1)
    if #entries == 0 then break end
    local entry = entries[1]
    scanned = scanned + 1
    local ok, err = pcall(prune_entry, entry)
    if not ok then
        -- 字段类型不符是 Lua 运行时错误（字符串），归于该条目；服务端错误（如写入时 OOM）是 table，照常抛出。
        if type(err) == 'table' and not corrupted(err) then error(err) end
        redis.call('ZREM', base .. ':expires', entry)
        quarantine(entry)
        table.insert(isolated, entry)
    end
end

return {removed, isolated}

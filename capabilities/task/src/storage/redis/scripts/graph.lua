-- 按 root id 读批次进度，不要求租约：返回 emitted、是否已 seal、未结束数，以及结算时累加的成功与失败数。
if op == 'batch' then
    local owner = load(task_key(request.id))
    if not owner or not owner.graph then return false end
    local batch_key = graph_key(owner.graph)
    local batch = load(batch_key)
    if not batch then return false end
    local counts = redis.call('HMGET', batch_key, 'succeeded', 'failed')
    return {batch.emitted, batch.sealed and 1 or 0, redis.call('ZCARD', batch_key .. ':pending'),
        tonumber(counts[1]) or 0, tonumber(counts[2]) or 0}
end

local root = leased(request.lease)
if not root then return false end
local id = root.id .. ':' .. root.incarnation
local key = graph_key(id)
local graph = load(key)

local function reply()
    local fields = redis.call('HMGET', key, 'cancel', 'mapper')
    return {cjson.encode(graph), fields[1], fields[2]}
end

if op == 'open' then
    if graph then
        if graph.definition_hash ~= request.graph.definition_hash then fail('CONFLICT') end
        local audit = stamp(task_key(root.id), root.cb)
        root.state = 3 + graph.phase
        save_stamped(task_key(root.id), root, audit)
        return reply()
    end
    if root.graph then fail('CORRUPT') end
    local audit = stamp(task_key(root.id), root.cb)
    graph = request.graph
    root.graph, root.state = id, 3
    redis.call('HSET', key, 'm', cjson.encode(graph), 'cancel', ARGV[3], 'a', created(root.cb, root.cb))
    save_stamped(task_key(root.id), root, audit)
    return reply()
end

if not graph or graph.closed or root.graph ~= id then fail('CORRUPT') end

if op == 'append' then
    -- 错误不会回滚已执行的写命令，整批校验全部通过后才开始写入。
    local fresh, emitted, reserved = {}, graph.emitted, graph.reserved_bytes
    for index, entry in ipairs(request.children) do
        local child = entry.record
        if child.type_hash ~= graph.child_type_hash then fail('INVALID') end
        local by_key = redis.call('HGET', key .. ':keys', child.child_key)
        local by_ordinal = redis.call('ZRANGEBYSCORE', key .. ':children', child.ordinal, child.ordinal)
        if by_key or #by_ordinal > 0 then
            if #fresh > 0 or #by_ordinal ~= 1 or by_key ~= child.id or by_ordinal[1] ~= child.id then fail('CONFLICT') end
            local existing = load(task_key(child.id))
            if not existing or existing.parent ~= id then fail('CORRUPT') end
            if existing.initial_digest ~= child.initial_digest then fail('CONFLICT') end
        else
            if graph.sealed or graph.phase ~= 0 then return 'sealed' end
            if child.ordinal ~= emitted then fail('CONFLICT') end
            reserved = add(reserved, tostring(entry.input_bytes + entry.key_bytes + graph.child_result_bytes))
            if emitted >= graph.max_children or less(graph.max_bytes, reserved) then return 'capacity' end
            if redis.call('EXISTS', task_key(child.id)) ~= 0 then fail('CONFLICT') end
            emitted = emitted + 1
            table.insert(fresh, index)
        end
    end
    if #fresh == 0 then return 'existing' end
    local audit = stamp(key, root.cb)
    for _, index in ipairs(fresh) do
        local child = request.children[index].record
        child.parent = id
        insert_task(child, ARGV[2 + index])
        redis.call('ZADD', key .. ':children', child.ordinal, child.id)
        redis.call('ZADD', key .. ':pending', child.ordinal, child.id)
        redis.call('HSET', key .. ':keys', child.child_key, child.id)
    end
    graph.emitted, graph.reserved_bytes = emitted, reserved
    save_stamped(key, graph, audit)
    return 'inserted'
end

if op == 'seal' then
    if graph.emitted ~= request.emitted then fail('CONFLICT') end
    local audit = stamp(key, root.cb)
    graph.sealed = true
    save_stamped(key, graph, audit)
    return true
end

if op == 'checkpoint_map' then
    if not graph.sealed or request.mapper ~= (graph.mode == 2) then fail('INVALID') end
    if graph.emitted ~= request.emitted then fail('CONFLICT') end
    local previous = redis.call('HGET', key, 'mapper')
    if graph.phase ~= 0 then
        if (request.mapper and previous ~= ARGV[3]) or (not request.mapper and previous) then fail('CONFLICT') end
        return true
    end
    local graph_audit, root_audit = stamp(key, root.cb), stamp(task_key(root.id), root.cb)
    graph.phase, root.state = 1, 4
    if request.mapper then redis.call('HSET', key, 'mapper', ARGV[3]) end
    save_stamped(key, graph, graph_audit)
    save_stamped(task_key(root.id), root, root_audit)
    return true
end

if op == 'reduce' then
    if graph.mode ~= 2 or graph.phase == 0 or redis.call('ZCARD', key .. ':pending') ~= 0 then fail('INVALID') end
    local graph_audit, root_audit = stamp(key, root.cb), stamp(task_key(root.id), root.cb)
    graph.phase, root.state = 2, 5
    save_stamped(key, graph, graph_audit)
    save_stamped(task_key(root.id), root, root_audit)
    return true
end

if op == 'progress' then
    return {reply(), graph.emitted - redis.call('ZCARD', key .. ':pending')}
end

if op == 'children' then
    local minimum = request.after and '(' .. tostring(request.after) or '-inf'
    local ids = redis.call('ZRANGEBYSCORE', key .. ':children', minimum, '+inf', 'LIMIT', 0, request.limit)
    local start = request.after and request.after + 1 or 0
    local expected = math.min(math.max(graph.emitted - start, 0), request.limit)
    if #ids ~= expected then fail('CORRUPT') end
    local children = {}
    for _, child_id in ipairs(ids) do
        local record = load(task_key(child_id))
        if not record or record.parent ~= id or record.ordinal ~= start + #children
            or record.type_hash ~= graph.child_type_hash then fail('CORRUPT') end
        local task = task_reply(record, true)
        if task[3] and #task[3] > graph.child_result_bytes then fail('CORRUPT') end
        table.insert(children, {record.ordinal, record.child_key, task})
    end
    return children
end

fail('INVALID')

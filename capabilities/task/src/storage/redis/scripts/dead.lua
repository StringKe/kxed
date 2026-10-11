local function dead(record)
    return record and record.state == 11 and visible(record)
end

if op == 'list' then
    local key = base .. ':dead' .. (request.identity and (':' .. request.identity) or '')
    local after = request.after
    local min = after and tostring(after.score) or '-inf'
    local found, offset = {}, 0
    while #found < request.limit do
        local page = redis.call('ZRANGEBYSCORE', key, min, '+inf', 'WITHSCORES', 'LIMIT', offset, 128)
        if #page == 0 then break end
        for i = 1, #page, 2 do
            local id, score = page[i], tonumber(page[i + 1])
            if not after or score > after.score or id > after.id then
                local record = load(task_key(id))
                if dead(record) then
                    table.insert(found, {id, record.kind, record.identity, record.version, score})
                    if #found >= request.limit then break end
                end
            end
        end
        offset = offset + #page / 2
    end
    return found
end

-- 按排名分页读全部死信并按声明计数：每次调用只读一页，大量死信不会长时间占住 Redis 的单线程。
if op == 'census' then
    local ids = redis.call('ZRANGE', base .. ':dead', request.start, request.start + request.count - 1)
    local rows, groups = {}, {}
    for _, id in ipairs(ids) do
        local record = load(task_key(id))
        if dead(record) then
            local group = tostring(record.kind) .. ' ' .. record.identity .. ' ' .. tostring(record.version)
            local row = groups[group]
            if not row then
                row = {tostring(record.kind), record.identity, record.version, 0}
                groups[group] = row
                table.insert(rows, row)
            end
            row[4] = row[4] + 1
        end
    end
    return {rows, #ids}
end

if op == 'requeue' then
    local old = load(task_key(request.id))
    if not dead(old) then return false end
    local record = request.record
    -- 脚本出错不回滚已执行的写命令，全部校验放在第一次写入之前。
    if old.idempotency ~= record.idempotency or load(task_key(record.id)) then fail('CONFLICT') end
    delete_task(old)
    if not record.scheduled and less(now_text, record.due) then record.due = now_text end
    insert_task(record, ARGV[3])
    return true
end

if op == 'purge' then
    local purged = 0
    for _, id in ipairs(request.ids) do
        local record = load(task_key(id))
        if dead(record) then
            local audit = stamp(task_key(id), request.by)
            record.expires = now_text
            save_stamped(task_key(id), record, audit)
            redis.call('ZADD', base .. ':expires', now, 'task:' .. id)
            purged = purged + 1
        end
    end
    return purged
end

fail('INVALID')

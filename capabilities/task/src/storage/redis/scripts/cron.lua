local function cron_key(id)
    return base .. ':cron:' .. id
end

local function cron_reply(record)
    local fields = redis.call('HMGET', cron_key(record.id), 'i', 'a')
    return {cjson.encode(record), fields[1], fields[2]}
end

local function cron_queue(record)
    local key = base .. ':cron-ready:' .. record.type_hash
    if record.state == 0 then
        redis.call('ZADD', key, tonumber(record.next_due), record.id)
    else
        redis.call('ZREM', key, record.id)
    end
end

if op == 'register' then
    local record = request.record
    local old = load(cron_key(record.id))
    local audit = created(request.by, request.by)
    if old then
        if old.type_hash ~= record.type_hash then fail('CONFLICT') end
        -- 已取消的记录只为旧代次保留历史，重建开启新代次，可以换成新的模板。
        if old.state ~= 1 then
            if old.fingerprint ~= record.fingerprint
                or redis.call('HGET', cron_key(old.id), 'i') ~= ARGV[3] then fail('CONFLICT') end
            return cron_reply(old)
        end
        local restored = updated(cron_key(old.id), request.by)
        restored.da, restored.db = nil, nil
        audit = cjson.encode(restored)
    end
    redis.call('HSET', cron_key(record.id), 'm', cjson.encode(record), 'i', ARGV[3], 'a', audit)
    redis.call('ZREM', base .. ':expires', 'cron:' .. record.id)
    cron_queue(record)
    return cron_reply(record)
end

if op == 'get' then
    local record = load(cron_key(request.id))
    if not record or (record.state ~= 0 and not less(now_text, record.expires)) then return false end
    return cron_reply(record)
end

if op == 'scan' then
    local records, corrupt = {}, {}
    for _, declaration in ipairs(request.declarations) do
        -- 本机跳过的计划游标不推进，多取同样条数才能让其后的计划进入扫描页。
        local ids = redis.call('ZRANGEBYSCORE', base .. ':cron-ready:' .. declaration, '-inf', now, 'LIMIT', 0, request.limit - #records - #corrupt + request.excluded_count)
        for _, id in ipairs(ids) do
            local raw = redis.call('HGET', cron_key(id), 'm')
            local ok, record = pcall(cjson.decode, raw or '')
            -- 读得出代次的损坏行按行上报，读不出的无法被排除，只能让整次扫描失败。
            if not ok or type(record) ~= 'table' or type(record.incarnation) ~= 'string' then fail('CORRUPT') end
            if request.excluded[id] ~= record.incarnation then
                if record.format == 1 and record.id == id and record.type_hash == declaration and record.state == 0 then
                    table.insert(records, cron_reply(record))
                else
                    table.insert(corrupt, {id, record.incarnation})
                end
                if #records + #corrupt >= request.limit then break end
            end
        end
        if #records + #corrupt >= request.limit then break end
    end
    return {now, records, corrupt}
end

if op == 'occurrences' then
    local key = base .. ':occurrences:' .. request.id .. ':' .. request.incarnation
    local minimum = request.after and '(' .. request.after .. ':~' or '-'
    local records, scanned, done, last = {}, 0, false, request.after
    while #records < request.limit and scanned < 128 do
        local entries = redis.call('ZRANGEBYLEX', key, minimum, '+', 'LIMIT', 0, 64)
        for _, entry in ipairs(entries) do
            local task_id = string.sub(entry, 22)
            local record = load(task_key(task_id))
            if not record then fail('CORRUPT') end
            if visible(record) then table.insert(records, {string.sub(entry, 1, 20), task_id}) end
            last, scanned = string.sub(entry, 1, 20), scanned + 1
            minimum = '(' .. last .. ':~'
            if #records >= request.limit then break end
        end
        if #entries < 64 then done = true; break end
    end
    return {records, last, done and 1 or 0}
end

if op == 'list' then
    -- 就绪集合只含仍会触发的计划；按 id 排序以与 SQL 的分页游标一致，代价是读出该声明的全部 id。
    local ids = redis.call('ZRANGE', base .. ':cron-ready:' .. request.declaration, 0, -1)
    table.sort(ids)
    local records = {}
    for _, id in ipairs(ids) do
        if not request.after or id > request.after then
            local record = load(cron_key(id))
            if record and record.state == 0 then table.insert(records, cron_reply(record)) end
            if #records >= request.limit then break end
        end
    end
    return records
end

local record = load(cron_key(request.id))
if not record or record.incarnation ~= request.incarnation then return false end

if op == 'replace' then
    local replacement = request.record
    if record.state == 1 or record.next_due ~= request.cursor or record.type_hash ~= replacement.type_hash then return false end
    local audit = updated(cron_key(record.id), request.by)
    redis.call('HSET', cron_key(record.id), 'm', cjson.encode(replacement), 'i', ARGV[3], 'a', cjson.encode(audit))
    redis.call('ZREM', base .. ':expires', 'cron:' .. record.id)
    cron_queue(replacement)
    return cron_reply(replacement)
end

if op == 'cancel' then
    if record.state == 1 then return false end
    local audit = updated(cron_key(record.id), request.by)
    audit.da, audit.db = now_micros, request.by
    record.state, record.next_due, record.expires = 1, '', add(now_text, request.retention)
    save_stamped(cron_key(record.id), record, cjson.encode(audit))
    cron_queue(record)
    redis.call('ZADD', base .. ':expires', tonumber(record.expires), 'cron:' .. record.id)
    return true
end

if op == 'advance' then
    local task = request.task
    if record.state ~= 0 or record.type_hash ~= task.type_hash or record.next_due ~= request.scheduled
        or less(now_text, request.scheduled) then return false end
    if redis.call('EXISTS', task_key(task.id)) ~= 0 then fail('CONFLICT') end
    local audit = stamp(cron_key(record.id), request.by)
    record.next_due, record.expires = request.next_due, add(now_text, request.retention)
    if record.next_due == '' then record.state = 2 end
    task.cron, task.occurrence = record.id .. ':' .. record.incarnation, request.occurrence
    insert_task(task, ARGV[3])
    redis.call('ZADD', base .. ':occurrences:' .. task.cron, 0, request.occurrence .. ':' .. task.id)
    save_stamped(cron_key(record.id), record, audit)
    cron_queue(record)
    if record.state == 2 then redis.call('ZADD', base .. ':expires', tonumber(record.expires), 'cron:' .. record.id) end
    return true
end

fail('INVALID')

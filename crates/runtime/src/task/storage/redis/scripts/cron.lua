local function cron_key(id)
    return base .. ':cron:' .. id
end

local function cron_reply(record)
    local fields = redis.call('HMGET', cron_key(record.id), 'i', 'a')
    return {cjson.encode(record), fields[1], fields[2]}
end

-- cron-catalog 是跨声明的全局 id 索引，无本地声明的计划同样保留在其中供 `cron list` 分页读取。
local function cron_queue(record)
    local key = base .. ':cron-ready:' .. record.type_hash
    local index = base .. ':cron-index:' .. record.type_hash
    local catalog = base .. ':cron-catalog'
    if record.state == 0 then
        redis.call('ZADD', key, tonumber(record.next_due), record.id)
        redis.call('ZADD', index, 0, record.id)
        redis.call('ZADD', catalog, 0, record.id)
    else
        redis.call('ZREM', key, record.id)
        redis.call('ZREM', index, record.id)
        redis.call('ZREM', catalog, record.id)
    end
end

-- 就绪集合与字典序索引由 cron_queue 同步维护；若索引条数少于就绪集合，单次调用按 cron-backfill 游标至多补齐 512 条并返回索引是否完整。
local function backfill_index(declaration)
    local ready = base .. ':cron-ready:' .. declaration
    local index = base .. ':cron-index:' .. declaration
    local progress = base .. ':cron-backfill:' .. declaration
    if redis.call('ZCARD', index) >= redis.call('ZCARD', ready) then
        redis.call('DEL', progress)
        return true
    end
    local start = tonumber(redis.call('GET', progress) or '0')
    local ids = redis.call('ZRANGE', ready, start, start + 511)
    if #ids > 0 then
        local args = {}
        for _, id in ipairs(ids) do
            table.insert(args, 0)
            table.insert(args, id)
        end
        redis.call('ZADD', index, unpack(args))
    end
    if #ids < 512 then
        redis.call('DEL', progress)
    else
        redis.call('SET', progress, start + #ids)
    end
    return redis.call('ZCARD', index) >= redis.call('ZCARD', ready)
end

if op == 'register' then
    local record = request.record
    local old = load(cron_key(record.id))
    local audit = created(request.by, request.by)
    if old then
        if old.type_hash ~= record.type_hash then fail('CONFLICT') end
        -- 已取消记录保留前一代次审计历史，重新注册时开启新代次并写入新模板。
        if old.state ~= 1 then
            if old.fingerprint ~= record.fingerprint
                or redis.call('HGET', cron_key(old.id), 'i') ~= ARGV[3] then fail('CONFLICT') end
            -- 重复注册同一有效计划时同步刷新就绪集合、声明索引与全局目录索引。
            cron_queue(old)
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

if op == 'latest' then
    local key = base .. ':occurrences:' .. request.id .. ':' .. request.incarnation
    local entries = redis.call('ZREVRANGEBYLEX', key, '+', '-', 'LIMIT', 0, 1)
    if #entries == 0 then return false end
    return {string.sub(entries[1], 1, 20), string.sub(entries[1], 22)}
end

if op == 'list' then
    -- 按字典序索引分页读取并顺带移除非活跃成员；索引尚未补齐时先推进一批回填并返回未完成，保持单次脚本耗时有界。
    if not backfill_index(request.declaration) then return {0, {}} end
    local index = base .. ':cron-index:' .. request.declaration
    local minimum = request.after and '(' .. request.after or '-'
    local records = {}
    while #records < request.limit do
        local wanted = request.limit - #records
        local ids = redis.call('ZRANGEBYLEX', index, minimum, '+', 'LIMIT', 0, wanted)
        for _, id in ipairs(ids) do
            local record = load(cron_key(id))
            if record and record.state == 0 then
                table.insert(records, cron_reply(record))
            else
                redis.call('ZREM', index, id)
            end
            minimum = '(' .. id
        end
        if #ids < wanted then break end
    end
    return {1, records}
end

if op == 'catalog' then
    -- 与 list 同一字典序游标；按名字筛选时一次至多看 512 个成员，返回看到的位置让调用方重发，单次脚本的阻塞时间有上界。
    local index = base .. ':cron-catalog'
    local wanted = {}
    for _, name in ipairs(request.tasks or {}) do wanted[name] = true end
    local minimum = request.after and '(' .. request.after or '-'
    local records, scanned, last, done = {}, 0, request.after, false
    while #records < request.limit and scanned < 512 do
        local count = math.min(64, 512 - scanned)
        local ids = redis.call('ZRANGEBYLEX', index, minimum, '+', 'LIMIT', 0, count)
        for _, id in ipairs(ids) do
            local record = load(cron_key(id))
            if record and record.state == 0 then
                if not request.tasks or wanted[record.name] then table.insert(records, cron_reply(record)) end
            else
                redis.call('ZREM', index, id)
            end
            last, scanned, minimum = id, scanned + 1, '(' .. id
            if #records >= request.limit then break end
        end
        if #ids < count and #records < request.limit then done = true; break end
    end
    return {records, last, done and 1 or 0}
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
    local admit = request.admit ~= false
    if admit and redis.call('EXISTS', task_key(task.id)) ~= 0 then fail('CONFLICT') end
    local audit = stamp(cron_key(record.id), request.by)
    record.next_due, record.expires = request.next_due, add(now_text, request.retention)
    if record.next_due == '' then record.state = 2 end
    -- 跳过积压或命中唯一键保留策略时只移动游标，不写重复任务与 occurrence。
    if admit then
        local holder = unique_holder(task)
        if not (holder and not (task.unique_replace and holder.state <= 1 and not holder.parent)) then
            if holder then replace_pending(holder, task, ARGV[4]) end
            if task.unique_period then task.unique_until = add(now_text, tostring(task.unique_period)) end
            task.unique_period, task.unique_replace = nil, nil
            if task.unique then redis.call('HSET', base .. ':unique', task.unique, task.id) end
            task.cron, task.occurrence = record.id .. ':' .. record.incarnation, request.occurrence
            insert_task(task, ARGV[3])
            redis.call('ZADD', base .. ':occurrences:' .. task.cron, 0, request.occurrence .. ':' .. task.id)
        end
    end
    save_stamped(cron_key(record.id), record, audit)
    cron_queue(record)
    if record.state == 2 then redis.call('ZADD', base .. ':expires', tonumber(record.expires), 'cron:' .. record.id) end
    return true
end

fail('INVALID')

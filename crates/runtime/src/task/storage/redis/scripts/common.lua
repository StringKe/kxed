local base = KEYS[1]
local op = ARGV[1]
local clock = redis.call('TIME')
local now = tonumber(clock[1]) * 1000 + math.floor(tonumber(clock[2]) / 1000)
local now_text = string.format('%.0f', now)
local now_micros = clock[1] .. string.format('%06d', tonumber(clock[2]))

local function fail(reason)
    error('KXED_' .. reason)
end

if redis.call('GET', base .. ':format') ~= '1' then
    fail('CORRUPT')
end

local function less(a, b)
    return #a < #b or (#a == #b and a < b)
end

local function add(a, b)
    local result, carry, i, j = '', 0, #a, #b
    while i > 0 or j > 0 or carry > 0 do
        local digit = carry
        if i > 0 then digit = digit + tonumber(string.sub(a, i, i)) end
        if j > 0 then digit = digit + tonumber(string.sub(b, j, j)) end
        result = tostring(digit % 10) .. result
        carry, i, j = math.floor(digit / 10), i - 1, j - 1
    end
    if less('9223372036854775807', result) then fail('INVALID') end
    return result
end

local function load(key)
    local raw = redis.call('HGET', key, 'm')
    if not raw then return nil end
    local ok, record = pcall(cjson.decode, raw)
    if not ok or type(record) ~= 'table' or record.format ~= 1 then fail('CORRUPT') end
    return record
end

-- pcall 捕获的记录损坏：脚本自身的 CORRUPT 与键类型不符；其他错误仍按原样抛出。
local function corrupted(err)
    if type(err) == 'table' then err = err.err end
    return type(err) == 'string'
        and (string.find(err, 'KXED_CORRUPT', 1, true) ~= nil or string.find(err, 'WRONGTYPE', 1, true) ~= nil)
end

-- 隔离集合只记录条目与隔离时刻，原 hash 保持不变，供人工核查。
local function quarantine(entry)
    redis.call('ZADD', base .. ':quarantine', now, entry)
end

local function save(key, record)
    redis.call('HSET', key, 'm', cjson.encode(record))
end

-- 读取并更新 a；错误不回滚已执行的写命令，调用方必须在该操作的第一次写入前求值。
local function updated(key, by)
    local raw = redis.call('HGET', key, 'a')
    local ok, audit = true, {}
    if raw then ok, audit = pcall(cjson.decode, raw) end
    if not ok or type(audit) ~= 'table' then fail('CORRUPT') end
    audit.ua, audit.ub = now_micros, by
    return audit
end

local function stamp(key, by)
    return cjson.encode(updated(key, by))
end

local function created(by, creator)
    return cjson.encode({ca = now_micros, cb = creator, ua = now_micros, ub = by})
end

local function save_stamped(key, record, audit)
    redis.call('HSET', key, 'm', cjson.encode(record), 'a', audit)
end

local function task_key(id)
    return base .. ':task:' .. id
end

local function graph_key(id)
    return base .. ':graph:' .. id
end

local function parent(record)
    if not record.parent then return nil end
    local graph = load(graph_key(record.parent))
    if not graph then fail('CORRUPT') end
    return graph
end

local function pinned(record)
    local graph = parent(record)
    return graph and (not graph.closed or less(now_text, graph.expires))
end

local function effective(record)
    local graph = parent(record)
    if record.state < 6 and graph and graph.closed then
        record.state, record.owner, record.lease_until, record.expires = 8, '', 0, graph.expires
        return redis.call('HGET', graph_key(record.parent), 'cancel')
    end
    return redis.call('HGET', task_key(record.id), 'r')
end

-- 不可见时返回生效的过期时刻；graph 已关闭的未结束 child 按 graph 的 expires 过期。
local function expired_at(record)
    local graph = parent(record)
    if record.state < 6 and (not graph or not graph.closed) then return nil end
    local expires = record.state < 6 and graph.expires or record.expires
    if less(now_text, expires) or pinned(record) then return nil end
    return expires
end

local function visible(record)
    return expired_at(record) == nil
end

local function task_reply(record, input)
    local result = effective(record)
    return {cjson.encode(record), input and redis.call('HGET', task_key(record.id), 'i') or false, result}
end

local function leased(lease)
    local record = load(task_key(lease.id))
    if not record then return nil end
    effective(record)
    if record.state >= 6 or record.incarnation ~= lease.incarnation or record.owner ~= lease.owner
        or record.generation ~= lease.generation or record.lease_until <= now then return nil end
    return record
end

-- 每个 (声明, 优先级) 对应独立 ready 集合并以到期时刻为分数；缺省 priority 字段时按 Normal（0）归入队列。
local function ready_key(record)
    return base .. ':ready:' .. record.type_hash .. ':' .. tostring(record.priority or 0)
end

local function queued(record)
    local key = ready_key(record)
    if record.state >= 6 then
        redis.call('ZREM', key, record.id)
    else
        redis.call('ZADD', key, math.max(tonumber(record.due), record.lease_until, 0), record.id)
    end
end

-- 互斥键占用：`:exclusive` 的 field 是键，值记持有者与它的租约到期时刻；占用随租约续期，到期即视为空闲。
local function exclusive_holder(record)
    if not record.exclusive then return nil end
    local ok, hold = pcall(cjson.decode, redis.call('HGET', base .. ':exclusive', record.exclusive) or '')
    if ok and type(hold) == 'table' and type(hold.lease_until) == 'number' and hold.lease_until > now then
        return hold.id
    end
    return nil
end

-- `:exclusive:until` 按占用到期时刻索引，持有者崩溃后没人再领同一个键时，读控制行的脚本据此删掉到期条目。
local function exclusive_hold(record)
    if not record.exclusive then return end
    redis.call('HSET', base .. ':exclusive', record.exclusive,
        cjson.encode({id = record.id, lease_until = record.lease_until}))
    redis.call('ZADD', base .. ':exclusive:until', record.lease_until, record.exclusive)
end

local function exclusive_release(record)
    if exclusive_holder(record) == record.id then
        redis.call('HDEL', base .. ':exclusive', record.exclusive)
        redis.call('ZREM', base .. ':exclusive:until', record.exclusive)
    end
end

-- 全局并发名额：`:slots:<声明>` 按租约到期时刻记持有者，领取时先删掉到期条目，崩溃的持有者因此按租期让出。
local function slot_release(record)
    if record.slots then
        redis.call('ZREM', base .. ':slots:' .. record.slots, record.id)
        record.slots = nil
    end
end

-- 唯一键：`:unique` 的 field 是摘要，值是最近接纳的持有者；挡不挡新提交只看持有者此刻的状态与它自己的窗口（unique_until，服务器时钟）。
local function unique_holder(record)
    if not record.unique then return nil end
    local id = redis.call('HGET', base .. ':unique', record.unique)
    local holder = id and load(task_key(id))
    if not holder or not visible(holder) then return nil end
    effective(holder)
    if holder.unique_until and not less(now_text, holder.unique_until) then return nil end
    if holder.state <= (record.unique_started and 1 or 5) then return holder end
    return nil
end

local function unlink_child(record)
    if not record.parent then return end
    local key = graph_key(record.parent)
    redis.call('ZREM', key .. ':children', record.id)
    redis.call('ZREM', key .. ':pending', record.id)
    redis.call('ZREM', key .. ':active', record.id)
    redis.call('ZREM', key .. ':parked', record.id)
    redis.call('HDEL', key .. ':keys', record.child_key)
end

-- wake 在结算写入之后执行，损坏的 parked child 只能隔离并经此带回 id，不能让已提交的操作报错。
local woken_corrupt = {}

local function parked_child(id)
    local child = load(task_key(id))
    if child and (child.id ~= id or type(child.type_hash) ~= 'string' or not tonumber(child.due)
        or type(child.state) ~= 'number' or type(child.lease_until) ~= 'number') then fail('CORRUPT') end
    return child
end

-- 被并发上限或重排窗口挡住的 child 移出 ready 队列，领取才不会每轮重新翻过它们；名额空出时按 ordinal 放回。
local function wake(graph_id)
    local key = graph_key(graph_id)
    local graph = load(key)
    if not graph or graph.closed then return end
    local pending = redis.call('ZRANGE', key .. ':pending', 0, 0, 'WITHSCORES')
    if not pending[2] then return end
    local slots = graph.max_in_flight - redis.call('ZCOUNT', key .. ':active', '(' .. now_text, '+inf')
    if slots <= 0 then return end
    local limit = '(' .. tostring(tonumber(pending[2]) + graph.reorder_window)
    for _, id in ipairs(redis.call('ZRANGEBYSCORE', key .. ':parked', '-inf', limit, 'LIMIT', 0, slots)) do
        local ok, child = pcall(parked_child, id)
        redis.call('ZREM', key .. ':parked', id)
        if not ok then
            quarantine('task:' .. id)
            table.insert(woken_corrupt, id)
        elseif child then
            queued(child)
        end
    end
end

local function delete_task(record)
    unlink_child(record)
    if record.idempotency ~= '' and redis.call('HGET', base .. ':idempotency', record.idempotency) == record.id then
        redis.call('HDEL', base .. ':idempotency', record.idempotency)
    end
    if record.unique and redis.call('HGET', base .. ':unique', record.unique) == record.id then
        redis.call('HDEL', base .. ':unique', record.unique)
    end
    if record.cron then
        redis.call('ZREM', base .. ':occurrences:' .. record.cron, record.occurrence .. ':' .. record.id)
    end
    redis.call('DEL', task_key(record.id))
    redis.call('ZREM', ready_key(record), record.id)
    redis.call('ZREM', base .. ':expires', 'task:' .. record.id)
    if record.state == 11 then
        redis.call('ZREM', base .. ':dead', record.id)
        redis.call('ZREM', base .. ':dead:' .. record.name, record.id)
    end
end

-- 记录过的声明，声明普查据此找到每个 ready 集合；所有 Task 记录都经 insert_task 写入。
local function insert_task(record, input)
    redis.call('HSETNX', base .. ':types', record.type_hash,
        cjson.encode({kind = record.kind, name = record.name, version = record.version}))
    record.input_format = string.byte(input, 1)
    redis.call('HSET', task_key(record.id), 'm', cjson.encode(record), 'i', input, 'a', created(record.cb))
    if record.idempotency ~= '' then
        redis.call('HSET', base .. ':idempotency', record.idempotency, record.id)
    end
    queued(record)
end

local function settle(record, status, result, expires, audit, keep_holds)
    if not keep_holds then
        exclusive_release(record)
        slot_release(record)
    end
    record.state, record.owner, record.lease_until, record.expires = status, '', 0, expires
    redis.call('HSET', task_key(record.id), 'm', cjson.encode(record), 'r', result, 'a', audit)
    queued(record)
    redis.call('ZADD', base .. ':expires', tonumber(expires), 'task:' .. record.id)
    -- 死信按进入时刻排序：全部死信一个集合，按声明名再分一个集合供过滤翻页。
    if status == 11 then
        redis.call('ZADD', base .. ':dead', now, record.id)
        redis.call('ZADD', base .. ':dead:' .. record.name, now, record.id)
    end
    if record.parent then
        local key = graph_key(record.parent)
        redis.call('ZREM', key .. ':pending', record.id)
        redis.call('ZREM', key .. ':active', record.id)
        redis.call('ZREM', key .. ':parked', record.id)
        -- 批次进度的计数；取消数由已结束总数减去这两项得到。
        if status == 6 then
            redis.call('HINCRBY', key, 'succeeded', 1)
        elseif status ~= 8 then
            redis.call('HINCRBY', key, 'failed', 1)
        end
        wake(record.parent)
    end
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

-- Replace：持有者还没开始（Scheduled 或 Queued）时按取消命令的写法取消它；图 child 随 root 处理，不单独替换。
local function replace_pending(holder, record, result)
    local expires = add(now_text, tostring(record.unique_replace))
    local graph, graph_audit = graph_closure(holder, 8, expires, record.cb)
    settle(holder, 8, result, expires, stamp(task_key(holder.id), record.cb))
    close_graph(holder, graph, graph_audit)
end

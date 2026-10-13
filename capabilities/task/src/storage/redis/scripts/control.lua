-- 共享控制行：`:control` 的 field 是 `<kind>:<name>`，值是客户端编码的行；带期限的行另记在 `:control:until`。
local control = base .. ':control'
local expiring = control .. ':until'

-- 到期的行在读取时删除：各进程按轮询间隔读取，暂停的期限因此按 Redis 时钟结束。
if op == 'control_rows' then
    for _, field in ipairs(redis.call('ZRANGEBYSCORE', expiring, '-inf', now)) do
        redis.call('HDEL', control, field)
        redis.call('ZREM', expiring, field)
    end
    return redis.call('HVALS', control)
end

if op == 'control_put' then
    local row = request.row
    row.until_unix_millis = '0'
    redis.call('ZREM', expiring, request.field)
    if request.expires_in ~= '0' then
        row.until_unix_millis = add(now_text, request.expires_in)
        redis.call('ZADD', expiring, tonumber(row.until_unix_millis), request.field)
    end
    redis.call('HSET', control, request.field, cjson.encode(row))
    return 1
end

if op == 'control_delete' then
    redis.call('HDEL', control, request.field)
    redis.call('ZREM', expiring, request.field)
    return 1
end

fail('INVALID')

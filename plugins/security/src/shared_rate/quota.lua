-- handler 内单个计数器的 GCRA，存储格式与 gcra.lua 相同：KEYS[1] 存理论到达时刻（微秒）。
-- ARGV 依次是发放间隔（微秒）、burst 与扣减次数 cost；cost 为 0 只读，放不下时不扣，负数是退回，最多回到满额。
-- 返回 {需要等待的微秒数, 理论到达时刻领先 now 的微秒数}，等待为 0 表示放行。
local time = redis.call('TIME')
local now = tonumber(time[1]) * 1000000 + tonumber(time[2])
local emission = tonumber(ARGV[1])
local tolerance = emission * tonumber(ARGV[2])
local cost = tonumber(ARGV[3])

local function store(arrival)
  local ttl = math.ceil((arrival - now) / 1000) + 1
  redis.call('SET', KEYS[1], string.format('%d', arrival), 'PX', ttl)
end

-- 与 gcra.lua 相同：读不出有限数字的值按空 key 处理，领先 now 超过 tolerance 的值当场改写为刚用满。
local stored = redis.pcall('GET', KEYS[1])
local arrival = type(stored) == 'string' and tonumber(stored) or nil
if arrival == nil or arrival ~= arrival or arrival == math.huge or arrival < now then
  arrival = now
elseif arrival > now + tolerance then
  arrival = now + tolerance
  store(arrival)
end
if cost < 0 then
  arrival = arrival + emission * cost
  if arrival <= now then
    redis.call('DEL', KEYS[1])
    return {0, 0}
  end
elseif cost > 0 then
  local excess = arrival + emission * cost - now - tolerance
  if excess > 0 then
    return {math.ceil(excess), arrival - now}
  end
  arrival = arrival + emission * cost
else
  return {0, arrival - now}
end
store(arrival)
return {0, arrival - now}

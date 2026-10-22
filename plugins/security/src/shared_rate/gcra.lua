-- GCRA，与进程内 governor 同一语义：每个 key 存理论到达时刻（微秒），burst 个请求可以同时到达。
-- KEYS 是本次请求要扣的各档；ARGV 依次是每档的发放间隔（微秒）与 burst。
-- 任一档超限时所有档都不扣，返回需要等待的微秒数；全部放行时写回并返回 0。
local time = redis.call('TIME')
local now = tonumber(time[1]) * 1000000 + tonumber(time[2])

local function store(key, arrival)
  local ttl = math.ceil((arrival - now) / 1000) + 1
  redis.call('SET', key, string.format('%d', arrival), 'PX', ttl)
end

-- 读不出有限数字的值（非数字、其他类型）按空 key 处理，放行时被覆盖写回。
-- 合法状态不会领先 now 超过 tolerance；更远的值来自服务器墙钟后跳，当场改写为刚用满，一个发放间隔后恢复。
local function arrival_of(key, tolerance)
  local stored = redis.pcall('GET', key)
  local arrival = type(stored) == 'string' and tonumber(stored) or nil
  if arrival == nil or arrival ~= arrival or arrival == math.huge or arrival < now then
    return now
  end
  if arrival > now + tolerance then
    store(key, now + tolerance)
    return now + tolerance
  end
  return arrival
end

local wait = 0
local next_arrivals = {}
for index, key in ipairs(KEYS) do
  local emission = tonumber(ARGV[index * 2 - 1])
  local tolerance = emission * tonumber(ARGV[index * 2])
  local next_arrival = arrival_of(key, tolerance) + emission
  local excess = next_arrival - now - tolerance
  if excess > wait then
    wait = excess
  end
  next_arrivals[index] = next_arrival
end
if wait > 0 then
  return math.ceil(wait)
end
for index, key in ipairs(KEYS) do
  store(key, next_arrivals[index])
end
return 0

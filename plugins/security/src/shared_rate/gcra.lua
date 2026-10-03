-- GCRA，与进程内 governor 同一语义：每个 key 存理论到达时刻（微秒），burst 个请求可以同时到达。
-- KEYS 是本次请求要扣的各档；ARGV 依次是每档的发放间隔（微秒）与 burst。
-- 任一档超限时所有档都不扣，返回需要等待的微秒数；全部放行时写回并返回 0。
local time = redis.call('TIME')
local now = tonumber(time[1]) * 1000000 + tonumber(time[2])
local wait = 0
local next_arrivals = {}
for index, key in ipairs(KEYS) do
  local emission = tonumber(ARGV[index * 2 - 1])
  local tolerance = emission * tonumber(ARGV[index * 2])
  local arrival = tonumber(redis.call('GET', key) or now)
  if arrival < now then
    arrival = now
  end
  local next_arrival = arrival + emission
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
  local ttl = math.ceil((next_arrivals[index] - now) / 1000) + 1
  redis.call('SET', key, string.format('%d', next_arrivals[index]), 'PX', ttl)
end
return 0

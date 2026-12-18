; 固定命名空间，任务 ID 对应唯一一行。owner = -1 代表 SQL NULL。
(set-logic ALL)
(declare-datatypes () ((Lease (lease (instance Int) (owner Int) (generation Int)))))
(declare-datatypes () ((Row (row (token Lease) (state Int) (until Int) (known Bool)))))
(declare-const r Row)
(declare-const a Lease)
(declare-const b Lease)
(declare-const t Int)
(declare-const u Int)
(assert (and (>= (owner a) 0) (>= (owner b) 0) (<= 0 t) (<= t u)))
(define-fun accepts ((x Row) (q Lease) (now Int)) Bool
  (and (known x) (<= 0 (state x)) (< (state x) 6)
       (= (owner (token x)) (owner q))
       (= (instance (token x)) (instance q))
       (= (generation (token x)) (generation q))
       (> (until x) now)))
(define-fun release ((x Row) (q Lease) (now Int)) Row
  (ite (accepts x q now)
       (row (lease (instance q) (- 1) (generation q)) (ite (= (state x) 0) 0 1) 0 (known x))
       x))

; 同一任务没有中途重领。第一条成功后，不论第二条携带什么令牌都不能交还。
(push)
(assert (and (accepts r a t) (accepts (release r a t) b u)))
(check-sat)
(pop)

; 未知格式、终态、过期或令牌任一分量不同都不能写入。
(push)
(assert (or (not (known r)) (< (state r) 0) (>= (state r) 6) (<= (until r) t)
            (distinct (token r) a)))
(assert (or (accepts r a t) (distinct (release r a t) r)))
(check-sat)
(pop)

; 允许同一进程重领任务或删除后复用 ID。前者必须递增代次，后者必须更换实例号。
(push)
(assert (and (= (token r) b) (= (owner a) (owner b))
             (or (distinct (instance a) (instance b)) (< (generation a) (generation b)))))
(assert (accepts r a u))
(check-sat)
(pop)

; 不同任务各自的检查时刻固定，只改变两条更新的次序。
(push)
(declare-const rows (Array Int Row))
(declare-const i Int)
(declare-const j Int)
(assert (distinct i j))
(define-fun step ((xs (Array Int Row)) (id Int) (q Lease) (now Int)) (Array Int Row)
  (store xs id (release (select xs id) q now)))
(assert (or (distinct (step (step rows i a t) j b u) (step (step rows j b u) i a t))
            (distinct (accepts (select (step rows i a t) j) b u) (accepts (select rows j) b u))))
(check-sat)
(pop)

; 条件按完整的 (任务 ID, 记录代次, 持有者, 领取序号) 匹配，不能拼接不同请求的分量。
(push)
(declare-const i Int)
(declare-const j Int)
(declare-const id Int)
(assert (distinct i j))
(define-fun in-batch () Bool
  (or (and (= id i) (= (token r) a)) (and (= id j) (= (token r) b))))
(define-fun picked () Bool
  (and (known r) (<= 0 (state r)) (< (state r) 6) (> (until r) t) in-batch))
(assert (distinct picked
  (or (and (= id i) (accepts r a t)) (and (= id j) (accepts r b t)))))
(check-sat)
(pop)

; ID 不重复，任取一条请求，其余 n 条至多更新 n 行。总数等于 n+1 时该请求必定命中。
(push)
(declare-const n Int)
(declare-const other Int)
(assert (and (<= 0 other) (<= other n)))
(assert (= (+ other (ite (accepts r a t) 1 0)) (+ n 1)))
(assert (not (accepts r a t)))
(check-sat)
(pop)

; 幂等键无过期残留，或残留已清除。0 表示没有有效记录，-1 表示内容冲突。
; 快照可以任意过时。锁定复核若命中，有效记录保持到本次决策结束。
(declare-const snapshot Int)
(declare-const atProbe Int)
(declare-const atInsert Int)
(declare-const candidate Int)
(declare-const same Bool)
(assert (and (>= snapshot 0) (>= atProbe 0) (>= atInsert 0) (> candidate 0)
             (distinct candidate atInsert) (distinct candidate snapshot)))
(define-fun checked () Int (ite (> snapshot 0) atProbe 0))
(assert (=> (and (> snapshot 0) (> atProbe 0)) (= atInsert atProbe)))
(define-fun answer ((id Int)) Int (ite same id (- 1)))
(define-fun result () Int
  (ite (> checked 0) (answer checked)
       (ite (= atInsert 0) candidate (answer atInsert))))

; 旧键被接管或已消失。不得返回失效的 ID，也不能把新任务错报为内容冲突。
(push)
(assert (and (> snapshot 0) (distinct snapshot atInsert)))
(assert (distinct result (ite (= atInsert 0) candidate (ite same atInsert (- 1)))))
(check-sat)
(pop)

; 原快照未命中，插入前竞争者提交。相同内容取回其 ID，不同内容拒绝。
(push)
(assert (and (= snapshot 0) (> atInsert 0)))
(assert (or (and same (distinct result atInsert)) (and (not same) (distinct result (- 1)))))
(check-sat)
(pop)

; 批首携带的表配置为 target。空前缀成立，按优先级取出的下一项只在配置相同时并入。
(push)
(declare-const queue (Array Int Int))
(declare-const target Int)
(declare-const k Int)
(declare-const j Int)
(assert (and (= target (select queue 0)) (>= k 0) (<= 0 j) (<= j k)))
(assert (=> (< j k) (= (select queue j) target)))
(assert (= (select queue k) target))
(assert (distinct (select queue j) target))
(check-sat)
(pop)

; 同一任务 ID 的本地记录绑定完整令牌。错误的请求不得修改或取走活跃占用。
(push)
(define-fun may-remove () Bool (= a (token r)))
(assert (and (accepts r b t) (distinct a b) may-remove))
(check-sat)
(pop)

; 进程保留了旧令牌 a 的本地索引，控制行仅含同一任务 ID 与领取序号。
; 该 ID 已由实例 b 复用，主记录检查必须阻止旧令牌删除或延期新占用。
(push)
(define-fun same-record () Bool (= (instance (token r)) (instance a)))
(assert (and (accepts r b t) (distinct (instance a) (instance b))
             (= (generation a) (generation b)) same-record))
(check-sat)
(pop)

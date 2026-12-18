(set-logic QF_FPBV)

; XLSX 用 binary64 写数。比较 i128 的回读值，判断写数时是否精确。
; 朝负无穷和正无穷舍入的结果相同时，整数才可由 binary64 精确表示。
(declare-const x (_ BitVec 64))
(define-fun n () (_ FloatingPoint 11 53) ((_ to_fp 11 53) RNE x))
(define-fun readBack () (_ BitVec 128) ((_ fp.to_sbv 128) RTZ n))
(define-fun exact () Bool (fp.eq ((_ to_fp 11 53) RTN x) ((_ to_fp 11 53) RTP x)))
(define-fun numeric () Bool (= readBack ((_ sign_extend 64) x)))
(push)
(assert (distinct numeric exact))
(check-sat)
(pop)

; 回执行号的无符号转换只能把低于 2^63 的值交给有符号整数分支。
(push)
(define-fun fits () Bool (= ((_ extract 63 63) x) #b0))
(assert (distinct fits (= ((_ zero_extend 64) x) ((_ sign_extend 64) x))))
(check-sat)
(pop)

; 读回时先拒绝小数，将有限整数经 i128 再窄化，避免 i64 边界处的饱和。
; +/-2^127 之外发生 i128 饱和，两个饱和值均不属于 i64。
(declare-const f (_ FloatingPoint 11 53))
(define-fun finite () Bool (and (not (fp.isNaN f)) (not (fp.isInfinite f))))
(define-fun whole () Bool (and finite (fp.eq f (fp.roundToIntegral RTZ f))))
(define-fun magnitude63 () (_ FloatingPoint 11 53) ((_ to_fp_unsigned 11 53) RNE #x8000000000000000))
(define-fun magnitude127 () (_ FloatingPoint 11 53) ((_ to_fp_unsigned 11 53) RNE #x80000000000000000000000000000000))
(define-fun cast () (_ BitVec 128)
  (ite (fp.geq f magnitude127) #x7fffffffffffffffffffffffffffffff
    (ite (fp.leq f (fp.neg magnitude127)) #x80000000000000000000000000000000
      ((_ fp.to_sbv 128) RTZ f))))
(define-fun fitsSigned () Bool (= cast ((_ sign_extend 64) ((_ extract 63 0) cast))))
(assert (distinct
  (and whole fitsSigned)
  (and whole (fp.geq f (fp.neg magnitude63)) (fp.lt f magnitude63))))
(check-sat)

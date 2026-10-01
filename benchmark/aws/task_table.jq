def med: sort | if length==0 then null elif length%2==1 then .[(length-1)/2] else (.[length/2-1]+.[length/2])/2 end;
def r(n): if .==null then "null" else (. * pow(10;n) | round / pow(10;n) | tostring) end;
def mib: . / 1048576;
. as $all
| [$all[] | select(.k=="scale") | .v] as $scale
| ($scale | map(.n)) as $ns
| (["FIXED mode n per_s speedup p50ms p95ms cpu_s rss_mib storage_errors workers"] +
   [ $ns[] as $n | ("normal","map_reduce") as $m
     | [$all[] | select(.k=="sample" and .v.mode==$m and .v.n==$n) | .v] as $s
     | ($scale[] | select(.n==$n)) as $sc
     | [ "FIXED", $m, ($n|tostring),
         ($s|map(.completed_per_second)|med|r(2)),
         (if $m=="normal" then $sc.normal_speedup else $sc.map_reduce_speedup end | r(3)),
         ($s|map(.result_p50_us/1000)|med|r(1)), ($s|map(.result_p95_us/1000)|med|r(1)),
         ($s|map(.cpu_seconds)|med|r(2)),
         ($s|map(.process_peak_rss_bytes|add|mib)|max|r(2)),
         ($s|map(.storage_errors)|add|tostring),
         ($s|map(.workers|length)|min|tostring) ] | join(" ") ])[],
  (["SUST mode n per_s speedup p50ms p95ms cpu_pct"] +
   [ $ns[] as $n | ("normal_sustained","map_reduce_sustained") as $m
     | [$all[] | select(.k=="sus" and .v.mode==$m and .v.n==$n) | .v] as $s
     | ($scale[] | select(.n==$n)) as $sc
     | [ "SUST", $m, ($n|tostring),
         ($s|map(.completed_per_second)|med|r(2)),
         (if $m=="normal_sustained" then $sc.normal_sustained_speedup else $sc.map_reduce_sustained_speedup end | r(3)),
         ($s|map(.result_p50_us/1000)|med|r(1)), ($s|map(.result_p95_us/1000)|med|r(1)),
         ($s|map(.cpu_percent)|med|r(1)) ] | join(" ") ])[],
  (["PHASE n admission submit_to_handler handler result_visibility (p50/p95 ms)"] +
   [ $ns[] as $n
     | [$all[] | select(.k=="sample" and .v.mode=="normal" and .v.n==$n) | .v.phase_p50_p95_us] as $p
     | [ "PHASE", ($n|tostring),
         ( ("admission","submit_to_handler","handler","result_visibility") as $ph
           | (($p|map(.[$ph][0]/1000)|med|r(1)) + "/" + ($p|map(.[$ph][1]/1000)|med|r(1))) ) ] | join(" ") ])[],
  (["GRAPH n prepare map children reduce settle (ms, mean per observation)"] +
   [ $ns[] as $n
     | [$all[] | select(.k=="sample" and .v.mode=="map_reduce" and .v.n==$n) | .v] as $s
     | [ "GRAPH", ($n|tostring),
         ( ("prepare","map","children","reduce","settle") as $ph
           | ($s|map(.graph_phase_seconds[$ph]*1000/.graph_phase_observations[$ph])|med|r(2)) ) ] | join(" ") ])[],
  (["IDLE n sessions cpu_pct rss_mib"] +
   [ $all[] | select(.k=="idle") | .v | ["IDLE", (.n|tostring), (.peer_sessions_per_app|tostring), (.cpu_percent|r(2)), (.peak_rss_bytes|mib|r(2))] | join(" ") ])[]

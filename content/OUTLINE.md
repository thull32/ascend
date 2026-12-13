# Ascend curriculum outline

Phases order the roadmap. Directory prefixes give order within a phase.
Lesson slugs listed here are the canonical slugs; keep them exactly.

## Phase 1 — Foundations

### Track `01-foundations` → slug `foundations` "Engineering Foundations" (icon: compass)

Module `01-complexity` "Complexity & the cost model"
1. why-big-o — The cost model: counting operations, the RAM model, why constants are dropped and when that lie hurts
2. asymptotic-notation — O, Ω, Θ, common classes, log intuition, comparing growth, reading complexity off code
3. amortized-analysis — Dynamic arrays, aggregate/accounting/potential methods, amortised vs average vs worst
4. space-complexity-and-memory-hierarchy — Space complexity, auxiliary vs total, caches, locality, why arrays beat linked lists in practice
5. recurrences-and-master-theorem — Recurrence trees, substitution, master theorem, solving common recurrences
6. benchmarking-reality — Constant factors, micro-benchmarks, when O(n log n) loses to O(n²), profiling before optimising

Module `02-how-code-runs` "How your code actually runs"
1. stack-heap-and-the-call-stack — Frames, return addresses, recursion depth, stack overflow, heap allocation
2. values-references-and-mutation — Value vs reference semantics across Python/JS/Go/Rust, aliasing bugs, copying costs
3. memory-management — Garbage collection (tracing, generational), reference counting, Rust ownership, leaks in GC languages
4. numbers-strings-unicode — Integer widths & overflow, floats & precision, strings, UTF-8/UTF-16, string building costs
5. from-source-to-execution — Compilers vs interpreters vs JITs, bytecode, why Python is slow, why Rust/Go are fast

Module `03-math-for-engineers` "Math that shows up at work and in interviews"
1. logarithms-and-exponentials — Log rules, halving, doubling, why log n is "free", powers of two you must know
2. modular-arithmetic-and-hashing-math — Mod, overflow-safe arithmetic, polynomial hashing, why primes
3. counting-and-combinatorics — Permutations, combinations, pigeonhole, inclusion-exclusion, counting subsets/paths
4. probability-for-engineers — Expected value, birthday paradox, reservoir sampling, randomised algorithms, load balancing math
5. bit-manipulation — AND/OR/XOR tricks, masks, counting bits, subsets via masks, two's complement
6. number-theory-essentials — GCD/LCM, primes & sieve, fast exponentiation, modular inverse

Module `04-problem-solving` "How to think about problems"
1. the-problem-solving-loop — Understand → examples → brute force → optimise → code → test; the protocol used in every lesson
2. invariants-and-loop-reasoning — Loop invariants, pre/post conditions, arguing correctness of two-pointer and binary search code
3. pattern-recognition — The catalogue of interview patterns and the signals that select each one
4. testing-your-own-code — Edge-case taxonomy, generating tests, tracing by hand, reading error output
5. communicating-while-solving — Thinking aloud, structuring explanations, complexity discussion, handling hints

## Phase 2 — Data structures & algorithms

### Track `02-data-structures` → slug `data-structures` "Core Data Structures" (icon: layers)

Module `01-arrays-strings` "Arrays and strings" (prereq: foundations/complexity)
1. arrays-and-dynamic-arrays — Contiguous memory, indexing, growth strategy, insertion costs, Python list/JS array/Vec internals
2. strings-in-depth — Immutability, builders, slicing costs, common string ops complexity, Unicode pitfalls
3. two-dimensional-arrays — Row-major layout, grids as graphs, matrix traversal patterns, in-place rotation/transposition
4. prefix-sums-and-difference-arrays — Range sums in O(1), 2D prefix sums, difference arrays for range updates
5. in-place-techniques — Two pointers, swap-based partitioning, reverse tricks, Dutch national flag

Module `02-linked-lists` "Linked lists"
1. linked-list-fundamentals — Nodes, pointers, singly/doubly, sentinels, when linked lists win (LRU, allocators)
2. reversal-and-runner-techniques — Iterative/recursive reversal, fast/slow pointers, middle, nth from end
3. cycle-detection — Floyd's algorithm and its proof, finding cycle start, applications beyond lists
4. merging-and-partitioning — Merge sorted lists, k-way merge, partition around value, reorder problems

Module `03-stacks-queues` "Stacks, queues and deques"
1. stacks-and-queues — Array/list implementations, ring buffers, queue via two stacks, complexity
2. monotonic-stack — Next greater element, histogram, stock span; the invariant and why it is O(n)
3. monotonic-deque — Sliding window maximum, the invariant, contrast with heaps
4. stack-applications — Parsing, expression evaluation, undo, DFS without recursion, call stacks

Module `04-hashing` "Hashing" (prereq: foundations/math-for-engineers)
1. hash-functions — What makes a good hash, uniformity, avalanche, hashing compound keys, hash DoS
2. hash-tables — Chaining vs open addressing, load factor, resizing, tombstones, real implementations (Python dict, Swiss tables)
3. hash-maps-in-interviews — Frequency counting, complement lookup, grouping, dedupe; the pattern family
4. ordered-maps-vs-hash-maps — When you need order: TreeMap/BTreeMap, sorted containers, skip lists
5. hashing-at-scale — Consistent hashing, rendezvous hashing, bloom filters preview, sharding keys

Module `05-trees` "Trees" (prereq: data-structures/linked-lists)
1. tree-fundamentals — Terminology, representations, recursion on trees, height/depth/size
2. binary-tree-traversals — Pre/in/post/level order, iterative versions, Morris traversal, choosing a traversal
3. binary-search-trees — Insert/search/delete, in-order property, validation, degenerate trees
4. balanced-trees — Why balance matters, AVL rotations, red-black intuition, B-trees preview
5. tree-recursion-patterns — Height, diameter, path sums, LCA, top-down vs bottom-up, returning tuples
6. n-ary-trees-and-serialization — General trees, serialisation/deserialisation, tries preview, file systems

Module `06-heaps` "Heaps and priority queues"
1. binary-heap-mechanics — Array layout, sift up/down, heapify in O(n), heap sort
2. priority-queues-in-practice — Scheduling, Dijkstra, event simulation, language PQ APIs, stability
3. top-k-and-k-way-merge — Top-k patterns, k-way merge, streaming median with two heaps
4. indexed-heaps-and-decrease-key — Decrease-key, lazy deletion, indexed heaps, when to use a balanced tree instead

Module `07-tries-and-string-structures` "Tries and string structures"
1. tries — Structure, insert/search/prefix, memory trade-offs, compressed tries, autocomplete
2. string-matching — Naive, KMP failure function, Rabin-Karp rolling hash, Z-algorithm
3. suffix-structures — Suffix arrays, LCP, suffix trees intuition, applications

Module `08-graphs` "Graphs" (prereq: data-structures/stacks-queues, data-structures/hashing)
1. graph-representations — Adjacency list/matrix/edge list, implicit graphs, directed/weighted, choosing a representation
2. breadth-first-search — Queue mechanics, levels, shortest path in unweighted graphs, multi-source BFS, grid BFS
3. depth-first-search — Recursive/iterative, discovery/finish times, edge classification, path finding
4. connectivity-and-cycles — Components, cycle detection (directed/undirected), bipartite check
5. topological-sort-and-dags — Kahn's algorithm, DFS ordering, DAG properties, dependency resolution, build systems
6. graphs-in-the-real-world — Social graphs, dependency graphs, state machines as graphs, modelling problems as graphs

### Track `03-algorithms` → slug `algorithms` "Algorithms" (icon: git-branch)

Module `01-sorting-searching` "Sorting and searching" (prereq: data-structures/arrays-strings)
1. comparison-sorts — Insertion, merge, quick (partition schemes, pivot choice), heap sort; stability and memory
2. non-comparison-sorts-and-lower-bounds — Counting, radix, bucket; the Ω(n log n) lower bound; what real sort() uses (Timsort, pdqsort)
3. binary-search — The invariant, first/last occurrence, rotated arrays, floating-point search, off-by-one discipline
4. binary-search-on-the-answer — Monotone predicates, minimise-the-maximum problems, capacity/threshold search
5. selection-and-order-statistics — Quickselect, median of medians, k-th smallest in practice

Module `02-recursion-backtracking` "Recursion and backtracking" (prereq: foundations/how-code-runs)
1. recursion-design — Base cases, trusting the recursive call, converting to iteration, tail calls
2. generating-combinatorial-objects — Subsets, permutations, combinations, handling duplicates
3. constraint-satisfaction — N-queens, sudoku, word search; pruning, ordering, bitmask state
4. from-backtracking-to-memoisation — Recognising overlapping subproblems; the bridge to DP

Module `03-dynamic-programming` "Dynamic programming" (prereq: algorithms/recursion-backtracking)
1. the-dp-mindset — Optimal substructure, overlapping subproblems, state definition, top-down vs bottom-up
2. one-dimensional-dp — Climbing stairs, house robber, coin change, decode ways; state transitions
3. grid-and-two-dimensional-dp — Unique paths, min path sum, obstacle grids, space optimisation
4. string-dp — LCS, edit distance, longest palindromic substring/subsequence, regex matching
5. knapsack-family — 0/1, unbounded, subset sum, partition, bounded; the transition template
6. sequence-dp — LIS (n² and n log n), maximum subarray, best time to buy/sell, state machines
7. interval-and-tree-dp — Matrix chain, burst balloons, DP on trees (rerooting intro), bitmask DP
8. dp-craft — Reconstructing solutions, memory optimisation, recognising DP in disguise, when DP is wrong

Module `04-greedy` "Greedy algorithms"
1. greedy-and-exchange-arguments — When greedy works, proving it, when it fails (coin systems)
2. interval-problems — Scheduling, merging, minimum arrows, meeting rooms; sorting keys that unlock greed
3. classic-greedy-algorithms — Huffman coding, jump game, gas station, task scheduling, Dijkstra as greedy

Module `05-graph-algorithms` "Graph algorithms" (prereq: data-structures/graphs, data-structures/heaps)
1. shortest-paths-dijkstra — Mechanics, proof sketch, heap implementation, 0-1 BFS, negative edges
2. bellman-ford-and-floyd-warshall — Relaxation rounds, negative cycles, all-pairs, when each applies
3. minimum-spanning-trees — Prim, Kruskal, cut property, union-find role
4. union-find — Path compression, union by rank, near-constant time, offline connectivity, Kruskal
5. strongly-connected-components — Tarjan, Kosaraju, condensation DAG, 2-SAT preview
6. bridges-articulation-and-flow — Low-link values, bridges/articulation points, max-flow intuition & bipartite matching
7. a-star-and-heuristic-search — Admissible heuristics, A* on grids, when it beats Dijkstra

Module `06-divide-and-conquer` "Divide and conquer"
1. divide-and-conquer-thinking — Recurrence, master theorem applied, merge sort and inversion counting
2. classic-divide-and-conquer — Closest pair, fast exponentiation, Karatsuba, majority element, Strassen intuition
3. fft-intuition — Polynomial multiplication, why FFT is O(n log n), where it appears in practice

Module `07-technique-mastery` "Technique mastery" (prereq: algorithms/sorting-searching)
1. sliding-window-mastery — Fixed/variable windows, shrink conditions, counts with hash maps, at-most-k trick
2. two-pointers-mastery — Opposite ends, same direction, three pointers, sorted-array assumptions
3. prefix-sums-and-hashing-tricks — Subarray sum equals k, modulo tricks, XOR prefix
4. meet-in-the-middle-and-randomisation — Splitting search spaces, randomised algorithms, reservoir sampling, hashing with random seeds
5. bit-tricks-in-algorithms — Bitmask enumeration, Gray codes, lowbit, bitset optimisations
6. sweep-line-and-geometry — Event sweeps (skyline, interval union, meeting rooms), orientation tests, convex hull (monotone chain), closest pair by sweep, floating-point precision

### Track `04-advanced-data-structures` → slug `advanced-data-structures` "Advanced Data Structures" (icon: box)

Module `01-balanced-trees` "Balanced search trees" (prereq: data-structures/trees)
1. avl-trees — Balance factors, rotations, insert/delete, when AVL beats red-black
2. red-black-trees — Properties, why they are used in std libraries, insertion cases intuition
3. b-trees-and-b-plus-trees — Fan-out, disk pages, why databases use them, range scans
4. treaps-skip-lists-and-splay — Randomised balance, skip lists (Redis), splay trees and locality

Module `02-range-queries` "Range query structures" (prereq: data-structures/trees)
1. segment-trees — Build, point update, range query, iterative implementation
2. lazy-propagation — Range updates, pending values, common bugs
3. fenwick-trees — Binary indexed trees, lowbit, prefix sums and inversions
4. sparse-tables-and-sqrt-decomposition — Idempotent RMQ, offline vs online, block decomposition

Module `03-probabilistic-structures` "Probabilistic data structures" (prereq: foundations/math-for-engineers)
1. bloom-filters — Bits, hash functions, false positive math, sizing, counting bloom filters, real uses (Cassandra, CDNs)
2. count-min-sketch-and-hyperloglog — Frequency estimation, cardinality estimation, error bounds, analytics at scale
3. minhash-and-lsh — Similarity estimation, near-duplicate detection, vector search preview

Module `04-caches-and-eviction` "Caches and eviction policies" (prereq: data-structures/hashing, data-structures/linked-lists)
1. lru-cache — Hash map + doubly linked list, O(1) everything, the classic interview design
2. lfu-and-modern-policies — O(1) LFU, ARC/2Q/TinyLFU intuition, what Redis/Caffeine actually do
3. cache-design-considerations — TTLs, sizing, hit ratio math, thundering herds, negative caching

Module `05-log-structured-and-disk-structures` "Disk-oriented structures" (prereq: advanced-data-structures/balanced-trees)
1. write-ahead-logs — Durability, fsync, group commit, replay, checkpointing
2. lsm-trees-and-sstables — Memtables, compaction strategies, read amplification, bloom filters in LSMs
3. b-tree-vs-lsm — Read/write/space amplification, workload fit, RocksDB vs InnoDB vs Postgres
4. merkle-trees-and-ring-buffers — Integrity verification, anti-entropy, ring buffers, lock-free SPSC queues

Module `06-advanced-strings` "Advanced string algorithms" (prereq: data-structures/tries-and-string-structures)
1. aho-corasick — Multi-pattern matching, failure links, applications (filters, IDS)
2. suffix-arrays-and-lcp — Construction, LCP array, longest repeated substring
3. manacher-and-palindromes — Linear-time palindromes, when to use expand-around-center instead

Module `07-spatial-and-persistent` "Spatial and persistent structures" (prereq: advanced-data-structures/balanced-trees)
1. spatial-indexes — Quadtrees, k-d trees, R-trees, geohash/S2/H3 cells, nearest-neighbour and range queries, how maps and ride-sharing index locations
2. persistent-and-immutable-structures — Path copying, fat nodes, persistent vectors and HAMTs (Clojure/Scala/Immutable.js), Git's object model, snapshots and undo

## Phase 3 — Interview patterns & practice

### Track `05-interview-patterns` → slug `interview-patterns` "Coding Interview Patterns" (icon: activity)
Each pattern lesson: the signal that selects the pattern, the template code, 2–3 fully worked problems with traces, variations, complexity, and pitfalls. Tag each with `pattern:<slug>` and link the problems in `problems:`.

Module `01-array-patterns` "Array & string patterns" (prereq: algorithms/technique-mastery)
1. two-pointers (pattern:two-pointers)
2. sliding-window (pattern:sliding-window)
3. prefix-sum (pattern:prefix-sum)
4. binary-search (pattern:binary-search)
5. sorting-based-patterns (pattern:sorting)
6. intervals (pattern:intervals)
7. cyclic-sort (pattern:cyclic-sort)
8. kadane-and-subarrays (pattern:subarray)
9. matrix-traversal (pattern:matrix)

Module `02-sequence-patterns` "Linked list, stack, heap & hashing patterns" (prereq: data-structures/heaps)
1. hash-map-patterns (pattern:hash-map)
2. fast-slow-pointers (pattern:fast-slow-pointers)
3. in-place-linked-list (pattern:linked-list)
4. stack-patterns (pattern:stack)
5. monotonic-stack-pattern (pattern:monotonic-stack)
6. top-k-elements (pattern:heap)
7. two-heaps (pattern:two-heaps)
8. k-way-merge (pattern:k-way-merge)

Module `03-tree-and-graph-patterns` "Tree & graph patterns" (prereq: algorithms/graph-algorithms)
1. tree-bfs (pattern:tree-bfs)
2. tree-dfs (pattern:tree-dfs)
3. graph-traversal (pattern:graph)
4. topological-sort-pattern (pattern:topological-sort)
5. union-find-pattern (pattern:union-find)
6. shortest-path-pattern (pattern:shortest-path)
7. trie-pattern (pattern:trie)

Module `04-combinatorial-patterns` "Backtracking, DP, greedy & design" (prereq: algorithms/dynamic-programming)
1. backtracking-pattern (pattern:backtracking)
2. dp-patterns (pattern:dynamic-programming)
3. greedy-pattern (pattern:greedy)
4. bit-manipulation-pattern (pattern:bit-manipulation)
5. math-and-geometry (pattern:math)
6. design-problems (pattern:design)

Module `05-interview-execution` "Executing the coding round"
1. the-45-minute-protocol — Minute-by-minute plan, what to say when
2. clarifying-and-scoping — Questions that matter, assumptions, constraints that change the approach
3. testing-live — Choosing test cases, tracing, catching bugs before the interviewer does
4. getting-unstuck — Recognising you are stuck, using hints, switching approaches gracefully
5. senior-signals-in-coding-rounds — What separates senior from mid-level in the same problem

## Phase 4 — Systems, networking & databases

### Track `06-systems-and-concurrency` → slug `systems` "Operating Systems & Concurrency" (icon: cpu)

Module `01-operating-systems` "Operating systems essentials" (prereq: foundations/how-code-runs)
1. processes-and-threads — Address spaces, context switches, scheduling, threads vs processes, containers
2. virtual-memory — Paging, TLB, page faults, mmap, memory-mapped files, OOM
3. io-and-syscalls — Blocking/non-blocking, epoll/kqueue/io_uring, file descriptors, zero-copy
4. filesystems-and-storage — Inodes, journaling, fsync semantics, SSD vs HDD, RAID basics

Module `02-concurrency` "Concurrency and parallelism" (prereq: systems/operating-systems)
1. races-mutexes-and-invariants — Data races, critical sections, mutex mechanics, lock granularity
2. deadlock — The four conditions, lock ordering, detection, timeouts, livelock/starvation
3. condition-variables-and-semaphores — Waiting correctly, spurious wakeups, bounded buffer
4. atomics-and-lock-free — CAS, memory ordering, ABA, lock-free queues, when to avoid them
5. thread-pools-and-work-stealing — Sizing, queues, backpressure, executor design
6. async-and-event-loops — Node's loop, Tokio, cooperative scheduling, blocking the loop, async pitfalls
7. actors-channels-and-csp — Go channels, Rust channels, Erlang actors; message passing vs shared memory
8. concurrency-interview-problems — Bounded buffer, readers-writers, dining philosophers, rate limiter, print in order

Module `03-performance-engineering` "Performance engineering"
1. profiling-and-measurement — Flame graphs, sampling vs instrumentation, p99 thinking, Amdahl's law
2. cpu-caches-and-memory-layout — Cache lines, false sharing, struct layout, SoA vs AoS, branch prediction
3. io-bound-vs-cpu-bound — Diagnosing, scaling strategies, connection pools, batching
4. benchmarking-pitfalls — Warm-up, JIT, noise, statistics, benchmarking in CI

### Track `07-databases` → slug `databases` "Databases Inside Out" (icon: database)

Module `01-relational-fundamentals` "Relational fundamentals" (prereq: data-structures/hashing)
1. the-relational-model — Relations, keys, normalisation (1NF–BCNF), when to denormalise
2. sql-and-query-plans — Joins (nested loop, hash, merge), EXPLAIN, statistics, the optimiser
3. indexes — B-tree/hash/GIN/BRIN, composite & covering indexes, selectivity, index-only scans, write cost
4. transactions-and-acid — Atomicity, durability via WAL, isolation as a spectrum
5. isolation-levels-and-anomalies — Dirty/non-repeatable/phantom reads, write skew, serialisable
6. mvcc-and-locking — Postgres MVCC, vacuum, row locks, deadlocks, advisory locks

Module `02-storage-and-scale` "Storage engines and scaling" (prereq: databases/relational-fundamentals)
1. storage-engine-internals — Pages, heap files, buffer pool, WAL, checkpoints, crash recovery
2. replication — Streaming/logical replication, lag, failover, read-your-writes
3. partitioning-and-sharding — Table partitioning, shard keys, resharding, cross-shard queries
4. connection-management — Pooling, PgBouncer, max connections math, timeouts

Module `03-nosql-and-specialised` "NoSQL and specialised stores"
1. key-value-stores-and-redis — Redis data structures, persistence (RDB/AOF), eviction, cluster mode
2. document-stores — MongoDB modelling, embedding vs referencing, indexes, transactions
3. wide-column-stores — Cassandra/Dynamo: partition keys, LSM, tunable consistency, anti-patterns
4. search-engines — Inverted indexes, Elasticsearch, relevance, analyzers
5. graph-time-series-and-vector-databases — When each fits, storage tricks, vector indexes (HNSW)
6. choosing-a-database — A decision framework: access patterns, consistency, scale, ops cost

Module `04-data-modeling-and-evolution` "Data modelling and schema evolution"
1. modelling-for-access-patterns — Start from queries, denormalisation, materialised views
2. schema-migrations-at-scale — Expand/contract, online DDL, backfills, feature flags for data
3. orms-and-n-plus-one — ORM pitfalls, N+1, lazy loading, raw SQL escape hatches, SeaORM in this app
4. caching-layers — Cache-aside vs read-through, invalidation, consistency with the database

### Track `08-networking` → slug `networking` "Networking from Wire to Web" (icon: network)

Module `01-fundamentals` "Networking fundamentals"
1. layers-and-encapsulation — OSI vs TCP/IP, headers, MTU, why layers exist
2. ip-addressing-and-routing — IPv4/IPv6, subnets, NAT, routing tables, BGP intuition, anycast
3. dns — Resolution path, caching, TTLs, record types, DNS-based load balancing, failure modes
4. udp-vs-tcp — Datagrams vs streams, when UDP wins, QUIC preview
5. tcp-deep-dive — Handshake, sequence/ack, retransmission, flow control, Nagle, teardown, TIME_WAIT
6. congestion-control — Slow start, AIMD, Cubic, BBR, bufferbloat, what latency graphs tell you
7. tls-and-pki — TLS 1.3 handshake, certificates, chains, mTLS, why HTTPS is fast now
8. nat-firewalls-and-cloud-networking — NAT/PAT tables and traversal (STUN/TURN/ICE), stateful firewalls and security groups, VPCs, subnets, private endpoints and peering, zero trust, egress costs

Module `02-application-protocols` "Application protocols" (prereq: networking/fundamentals)
1. http-1-1 — Semantics, headers, caching (ETag, Cache-Control), keep-alive, head-of-line blocking
2. http-2-and-http-3 — Multiplexing, HPACK, server push, QUIC, 0-RTT, when to adopt
3. real-time-transports — WebSockets, SSE (as used in this app), long polling, WebRTC intro
4. grpc-and-protobuf — Binary encoding, streaming, deadlines, versioning, when REST is better
5. api-styles — REST vs GraphQL vs RPC, idempotency, pagination, error design
6. cdns-and-edge — Caching hierarchy, cache keys, invalidation, edge compute, Netflix Open Connect
7. load-balancing — L4 vs L7, algorithms, health checks, sticky sessions, global LB

Module `03-network-algorithms` "Network algorithms" (prereq: algorithms/graph-algorithms)
1. routing-algorithms — Link-state (Dijkstra/OSPF), distance-vector (Bellman-Ford/RIP), path-vector (BGP)
2. reliable-delivery-algorithms — Sliding window, go-back-n, selective repeat, sequence numbers
3. error-detection — Checksums, CRC, hashes; what each layer verifies
4. rate-limiting-algorithms — Token bucket, leaky bucket, sliding window log/counter, distributed limiting
5. consistent-hashing-and-routing — Ring, virtual nodes, rendezvous hashing, request routing in meshes

Module `04-networking-in-practice` "Networking in practice"
1. latency-bandwidth-and-math — RTT, bandwidth-delay product, tail latency, back-of-envelope estimates
2. timeouts-retries-and-backoff — Timeout budgets, exponential backoff with jitter, idempotency, retry storms
3. connection-pooling-and-keep-alive — Pool sizing, connection reuse, DNS + pool interactions
4. debugging-the-network — curl, dig, tcpdump, mtr, reading a packet capture
5. service-meshes-and-proxies — Reverse proxies, sidecars, mTLS, observability at L7

## Phase 5 — System design & big data

### Track `09-system-design` → slug `system-design` "System Design" (icon: server)

Module `01-building-blocks` "System design building blocks" (prereq: databases/relational-fundamentals, networking/application-protocols)
1. the-design-interview-method — Requirements, estimates, API, data model, high-level, deep dive, wrap-up
2. back-of-envelope-estimation — Latency numbers, throughput, storage, QPS, cost; worked estimates
3. scalability-primitives — Stateless services, horizontal scaling, load balancers, autoscaling
4. caching-strategies — Levels, cache-aside/read-through/write-through/write-behind, invalidation, stampedes
5. database-scaling — Read replicas, sharding strategies, hot keys, secondary indexes across shards
6. consistency-models — Linearizability, sequential, causal, eventual; read-your-writes; what clients see
7. cap-and-pacelc — What CAP actually says, PACELC, choosing per operation
8. idempotency-and-retries — Idempotency keys, exactly-once illusions, deduplication
9. queues-and-async-processing — Kafka vs RabbitMQ vs SQS, delivery guarantees, DLQs, ordering
10. event-driven-architecture — Events vs commands, choreography vs orchestration, schema evolution
11. microservices-vs-monolith — Boundaries, data ownership, the distributed monolith trap
12. api-design-and-versioning — Contracts, backwards compatibility, pagination, rate limits
13. observability — Metrics, logs, traces, SLOs/SLIs, alerting, what to instrument
14. resilience-patterns — Timeouts, circuit breakers, bulkheads, backpressure, load shedding, chaos
15. security-in-design — AuthN/AuthZ, OAuth/OIDC, secrets, encryption, rate limiting, threat modelling

Module `02-distributed-systems` "Distributed systems" (prereq: system-design/building-blocks, systems/concurrency)
1. time-and-ordering — Physical clocks, NTP, Lamport clocks, vector clocks, happens-before
2. replication-strategies — Leader/follower, multi-leader, leaderless, quorums, conflict resolution
3. consensus-raft — Leader election, log replication, safety, membership changes, real Raft (etcd)
4. paxos-and-zab-intuition — Why consensus is hard, Paxos roles, ZooKeeper's ZAB
5. distributed-transactions — 2PC, its failure modes, sagas, transactional outbox
6. partitioning-and-rebalancing — Consistent hashing, rebalancing without downtime, hot spots
7. failure-detection-and-leases — Heartbeats, timeouts, leases, fencing tokens
8. distributed-locks-and-coordination — Redlock debate, ZooKeeper/etcd locks, leader election patterns
9. exactly-once-semantics — Idempotent producers, transactional messaging, dedupe stores
10. gossip-and-anti-entropy — Membership, Merkle-based repair, SWIM
11. crdts-and-collaboration — CRDT types, OT vs CRDT, Google Docs-style systems

Module `03-case-studies` "Case studies" (prereq: system-design/distributed-systems)
Each: requirements → estimates → API → data model → high-level design (Mermaid) → deep dives → failure modes → senior follow-ups.
1. url-shortener
2. rate-limiter
3. distributed-key-value-store
4. news-feed
5. chat-system
6. video-streaming-netflix — Encoding pipeline, Open Connect CDN, adaptive bitrate, playback telemetry, personalisation pipeline
7. video-upload-pipeline
8. search-autocomplete
9. notification-system
10. ride-sharing
11. payment-system
12. distributed-cache
13. metrics-and-logging-platform
14. web-crawler
15. collaborative-editing
16. ticket-booking
17. ad-click-aggregation
18. netflix-microservices-and-resilience — Zuul/Eureka/Hystrix lineage, chaos engineering, regional failover

Module `04-senior-design-skills` "Designing like a senior"
1. articulating-trade-offs — Frameworks for comparing options, saying what you would not do
2. designing-for-failure — Failure taxonomy, blast radius, graceful degradation, DR and multi-region
3. capacity-planning-and-cost — Growth modelling, cost per request, reserved vs on-demand thinking
4. migrations-and-evolution — Strangler fig, dual writes, backfills, deprecations
5. presenting-a-design — Whiteboard flow, time management, driving the conversation, the senior bar

### Track `10-big-data` → slug `big-data` "Big Data & Streaming" (icon: workflow)

Module `01-batch-processing` "Batch processing" (prereq: system-design/building-blocks)
1. mapreduce — The model, shuffles, combiners, why it mattered, why it was replaced
2. distributed-file-systems — HDFS/S3 semantics, blocks, replication, consistency of object stores
3. spark — RDDs/DataFrames, lazy execution, shuffles, partitioning, joins, skew
4. columnar-formats-and-lakehouses — Parquet/ORC, predicate pushdown, Iceberg/Delta, table formats
5. olap-engines — ClickHouse/BigQuery/Presto/Trino architectures, vectorised execution

Module `02-streaming` "Stream processing" (prereq: big-data/batch-processing)
1. kafka-internals — Partitions, replication/ISR, consumer groups, offsets, retention, exactly-once
2. stream-processing-model — Event time vs processing time, windows, watermarks, late data
3. stateful-streaming — State backends, checkpoints, Flink/Kafka Streams, rescaling
4. lambda-vs-kappa — Architectures, reprocessing, stream-table duality
5. change-data-capture — Debezium, outbox, keeping caches and search in sync

Module `03-data-platforms` "Data platforms"
1. etl-elt-and-orchestration — Pipelines, Airflow/Dagster, idempotent jobs, backfills
2. dimensional-modelling — Star/snowflake schemas, slowly changing dimensions
3. data-quality-lineage-and-governance — Contracts, tests, lineage, privacy at scale
4. ml-data-pipelines — Feature stores, training/serving skew, Netflix's data platform patterns

### Track `15-fabric-networking` → slug `fabric-networking` "Data Center & AI Fabric Networking" (icon: network, phase 5)

For software engineers joining or interviewing with network organisations: how data center, backbone and AI fabrics
actually work, from the first frame to RoCE congestion control, without configuring a device. Self-contained: assumes
no networking background beyond everyday use. Every lesson is built on the same reference fabric (see the track intro).
Visualisations: the `fabric` family (topologies with links, header stacks and per-device tables) plus `network`.

Module `01-from-zero` "Networking from zero: how a packet really moves"
1. links-frames-and-ethernet — NICs, ports and links; link speeds 1G to 800G; bits on the wire; serialisation and propagation delay with numbers; the Ethernet frame field by field (preamble, MACs, EtherType, payload, FCS); MAC addresses (OUI, unicast/multicast/broadcast); MTU 1500 vs 9000 jumbo; full duplex; what an interface counter is
2. switches-vlans-and-loops — Switching: MAC learning table, aging, flooding unknown unicast, broadcast domains; VLANs and the 802.1Q tag, access vs trunk ports; why loops kill L2 (broadcast storms), spanning tree and why fabrics avoid it; link aggregation (LACP) and MLAG intro
3. ip-addressing-and-subnets — IPv4 structure, CIDR and subnet math worked by hand (network, broadcast, hosts), private ranges, /31 point-to-point and /32 loopbacks, why routers have loopbacks, IPv6 addressing essentials (/64, link-local, SLAAC)
4. the-routing-table — Longest-prefix match worked on a real table, connected/static/dynamic routes, default route, administrative distance and metrics, RIB vs FIB, recursive next-hop resolution, ECMP entries; how a router decides in nanoseconds (TCAM and tries)
5. arp-and-the-default-gateway — Same-subnet vs off-subnet decision, ARP request/reply and cache, gratuitous ARP, proxy ARP, IPv6 neighbour discovery; the interview question "server can't ping its default gateway": the layer-by-layer checklist
6. the-packet-walk — Hop-by-hop forwarding: MAC rewritten every hop, IP kept, TTL decremented, checksum updated; traceroute's mechanism; the full "new laptop, join Wi-Fi, open a website" walk in ten steps (Wi-Fi association, DHCP, DNS, ARP, NAT, ISP and BGP, TCP, TLS, HTTP, render) with what breaks at each step
7. transport-as-the-network-sees-it — Ports and the 5-tuple (and why ECMP and firewalls care), TCP as the network sees it (handshake, windows, retransmits, MSS), MTU, fragmentation and path-MTU discovery black holes, UDP as the carrier for tunnels (VXLAN, RoCEv2, QUIC)
8. planes-asics-and-network-operating-systems — Control, data and management planes; switch ASICs, pipelines, TCAM and buffers; FIB programming; punted packets and control-plane policing; out-of-band management networks; what a NOS is (Cumulus/NVUE, SONiC, EOS, Junos) and why "the protocol is up" is not "traffic flows"
9. how-linux-sends-and-receives-packets — The host side: socket buffers, the kernel stack, qdiscs, driver rings and DMA, interrupts and NAPI, offloads (TSO, GRO, checksum), RSS and IRQ affinity, network namespaces, veth and bridges; where packets get dropped on a host and the counters that show it

Module `02-fabric-architecture` "Data center fabric architecture" (prereq: fabric-networking/from-zero)
1. clos-and-leaf-spine — Three-tier access/aggregation/core and why it broke; east-west vs north-south traffic; Charles Clos's 1953 non-blocking network; leaf-spine: any leaf to any leaf in two hops; scale math (spine port count bounds leaves), oversubscription ratios worked; growing by adding spines; super-spines, pods and 5-stage Clos
2. ecmp-and-hashing — Equal-cost multipath, hashing the 5-tuple, hash polarisation, elephant and mice flows, collisions, resilient hashing on member failure, flowlets and adaptive routing preview, entropy for tunnelled traffic (outer UDP source port), gray failures that silently eat a share of traffic
3. optics-cabling-and-the-physical-layer — SFP, QSFP, OSFP; DAC, AOC and fibre; single-mode vs multimode; 100G/400G/800G lanes and breakouts; FEC; light levels (DOM), CRC/FCS errors, flapping; bring-up miscabling and how LLDP catches it; why physical failures dominate incident counts
4. connecting-sites-and-backbones — Data center interconnect, leased circuits and subsea, latency from distance (about 5 microseconds per km in fibre), sparse inter-site designs (the two-circuit square vs a full mesh, failover at half capacity), metro vs long-haul, capacity planning for failure, north-south edges to ISPs and clouds
5. redundancy-and-failure-domains — Everything in pairs; MLAG vs EVPN multihoming (preview); blast radius and failure domains; N+1 and headroom math; draining and maintenance as a design input; what actually fails (optics, links, line cards, software, people) and how a fabric degrades instead of failing

Module `03-underlay` "The underlay: routing inside the fabric" (prereq: fabric-networking/fabric-architecture)
1. what-routing-protocols-do — The job (fill the RIB automatically, react to failure), IGP vs EGP, link-state vs distance-vector vs path-vector in one table (linking the algorithms lesson), convergence; the underlay's single job in a fabric: every loopback reachable from everywhere; OSPF in brief (areas, LSAs, DR/BDR) and how it differs from IS-IS
2. is-is-from-zero — Origin in OSI, runs directly on layer 2 (not IP), system IDs and NETs, hellos and three-way adjacencies, LSPs, sequence numbers and remaining lifetime, flooding and CSNP/PSNP, SPF, levels L1/L2 and areas, wide metrics, the overload bit; why large backbones choose it
3. bgp-as-the-underlay — RFC 7938 BGP-only data centers: ASN per leaf or per tier, why one protocol everywhere is attractive, AS-path loop prevention in a Clos, allowas-in, BGP unnumbered (IPv6 link-local next hops), comparison with an IS-IS underlay (the "why IS-IS and not eBGP?" interview question answered both ways)
4. convergence-and-bfd — What happens between a fibre cut and recovered traffic: detection (carrier loss, BFD timers worked), propagation (flooding, update pacing), computation (SPF throttling), FIB programming time; microloops; graceful restart; realistic end-to-end numbers
5. underlay-failures-in-production — The adjacency-down checklist (interface, MTU mismatch, authentication, level/area, duplicate system ID, timers), flapping and dampening, scope first (one adjacency vs all on a box); case study: a purge storm when a device's clock jumped and it aged out every LSP; costing out a device with metrics or the overload bit

Module `04-bgp-fundamentals` "BGP from first principles" (prereq: fabric-networking/underlay)
1. what-bgp-is-for — Autonomous systems and ASNs (2- and 4-byte, private and documentation ranges), the internet as a network of networks, why policy beats shortest path, eBGP vs iBGP, where BGP runs in a data center, a backbone and the internet
2. bgp-sessions-and-the-fsm — BGP over TCP port 179, OPEN (version, ASN, hold time, router ID, capabilities), KEEPALIVE, UPDATE, NOTIFICATION; the FSM Idle, Connect, Active, OpenSent, OpenConfirm, Established traced; hold timers worked; why a session sits in Active; troubleshooting a session that will not come up
3. updates-attributes-and-ribs — The UPDATE message: NLRI, withdrawn routes, path attributes (ORIGIN, AS_PATH, NEXT_HOP, LOCAL_PREF, MED, COMMUNITIES); Adj-RIB-In, Loc-RIB, Adj-RIB-Out; from best path to RIB to FIB; multiprotocol BGP, AFI/SAFI and why BGP carries IPv6, VPNs and EVPN
4. ibgp-loops-and-next-hops — AS_PATH loop detection for eBGP; iBGP split horizon and why it forces a full mesh (n(n-1)/2 sessions worked); next-hop unchanged across iBGP, next-hop-self; recursive next-hop resolution through the IGP: BGP says which exit, the IGP says how to get there
5. route-reflectors — Route reflection rules (client, non-client, eBGP), ORIGINATOR_ID and CLUSTER_LIST loop prevention, placement out of the forwarding path, redundant reflector pairs, hidden paths and ADD-PATH, confederations in brief; what happens when one or both reflectors fail
6. the-best-path-algorithm — The decision process step by step (weight as a vendor extension, LOCAL_PREF, locally originated, AS_PATH length, ORIGIN, MED and its comparison rules, eBGP over iBGP, IGP cost to next hop, multipath, oldest path, router ID), worked on three competing routes; what "best" means operationally
7. the-bgp-black-hole — The classic trap: BGP only on the edge routers, the transit router has no route and drops traffic while every session is up; why encapsulation (MPLS, VXLAN) or BGP everywhere fixes it; next hops the IGP cannot resolve; why "session Established" is not a health check

Module `05-bgp-in-the-real-world` "BGP in the real world" (prereq: fabric-networking/bgp-fundamentals)
1. policy-and-communities — Import and export policy, prefix lists and route maps as concepts (match and set), standard, extended and large communities, well-known communities (NO_EXPORT, NO_ADVERTISE, GRACEFUL_SHUTDOWN, BLACKHOLE), tagging routes at ingress and acting at egress
2. traffic-engineering-with-bgp — The two-ISP problem worked end to end: LOCAL_PREF for egress, AS-path prepending, MED, upstream communities and more-specific announcements for ingress (and why ingress can only be influenced), anycast services, what you cannot control
3. how-the-internet-is-glued-together — Transit vs peering, tier-1 networks, internet exchanges and route servers, the valley-free rule (Gao-Rexford), full-table size and growth, cloud and CDN interconnection, what a public interconnection fabric sells
4. leaks-hijacks-and-rpki — Route leaks and hijacks with public incidents (YouTube 2008, the 2021 Facebook withdrawal), more-specific wins, IRR filtering, RPKI ROAs and route origin validation, max-prefix limits, what BGPsec and ASPA add
5. convergence-and-scale — Path hunting after a withdrawal, MRAI timers, BGP PIC and precomputed backups, ADD-PATH, graceful restart and long-lived graceful restart, route flap dampening, RIB and FIB scale limits, monitoring with BMP
6. operating-bgp-safely — Maintenance ordering (withdraw BGP before costing out the IGP, and the outage when it is done backwards), graceful shutdown, max-prefix and filters as guard rails, the session troubleshooting playbook, what to monitor beyond session state (prefix counts, next-hop resolvability, route churn)

Module `06-overlays-vxlan-evpn` "Overlays: VXLAN, EVPN and multi-tenancy" (prereq: fabric-networking/bgp-fundamentals)
1. why-overlays — Tenants want layer-2 segments and isolation, the fabric wants a routed layer-3 underlay; the 4094-VLAN limit; underlay vs overlay; tunnels as labels on a parcel (the delivery-network analogy); what lives on leaves vs spines
2. vxlan-encapsulation — VTEPs, the 24-bit VNI, the full header stack (outer Ethernet, outer IP, UDP 4789, VXLAN, inner frame) byte by byte, 50 bytes of overhead and the MTU consequence, outer UDP source port as flow entropy, flood-and-learn VXLAN and why it was not enough
3. evpn-the-control-plane — BGP EVPN (AFI 25, SAFI 70), route types 1 to 5 with types 2, 3 and 5 in depth, route distinguishers and route targets, MAC mobility sequence numbers, ARP/ND suppression; how a leaf learns where a MAC lives without flooding
4. vrfs-and-multi-tenancy — VRFs and overlapping tenant addresses, RD vs RT (unique vs import/export), L2VNI vs L3VNI, asymmetric vs symmetric IRB, the distributed anycast gateway, route leaking between VRFs and to the internet
5. bum-traffic — Broadcast, unknown unicast and multicast in an overlay; ingress replication from type-3 routes vs underlay multicast (PIM sparse mode, rendezvous points, the DR and assert); replication cost math; which one large fabrics choose and why
6. evpn-multihoming — Dual-attached servers: ethernet segments and ESIs, designated forwarder election, aliasing and load balancing, mass withdrawal with type-1 routes, type-4 routes, split horizon; EVPN multihoming vs MLAG
7. the-overlay-packet-walk — Host A on a leaf in one site to host B on a leaf in another: every lookup and every header at every hop (EVPN lookup at ingress, VXLAN encap, underlay forwarding on outer IP only, decap); then the failure version: a duplicated RD/RT that leaks tenant routes, and the troubleshooting checklist
8. mpls-and-segment-routing — Labels, push/swap/pop, LSPs, LDP and RSVP-TE in brief, L3VPN (VPNv4) as the ancestor of EVPN, SR-MPLS and SRv6, when backbones choose MPLS and when data centers choose VXLAN

Module `07-ai-fabrics` "AI and HPC fabrics: GPUs, RDMA and RoCE" (prereq: fabric-networking/fabric-architecture)
1. why-ai-traffic-is-different — A training step (compute, then communicate), synchronous collectives and why the slowest flow sets job time, elephant flows with little entropy, incast, the cost of an idle GPU, job completion time as the metric that matters
2. parallelism-tp-pp-dp — Data, tensor, pipeline and expert parallelism: what each sends over the network, how much and when (worked for a concrete model), why tensor parallelism stays inside a server, placement and rack-awareness
3. collectives-and-nccl — All-reduce, all-gather, reduce-scatter, broadcast; ring vs tree algorithms with the 2(n-1)/n bandwidth math worked; bus bandwidth vs algorithm bandwidth; NCCL's workflow from communicator to topology detection to algorithm and protocol choice to channels
4. scale-up-nvlink-and-nvswitch — PCIe limits, NVLink and NVSwitch, the NVL72 rack-scale domain, scale-up vs scale-out, GPUDirect (P2P and RDMA), what changes in the network when the scale-up domain grows
5. rdma-from-zero — Why the kernel path is too slow for AI, kernel bypass and zero copy, verbs, queue pairs (RC, UC, UD), memory registration and keys, one-sided READ/WRITE vs two-sided SEND/RECV, completion queues, traced end to end
6. infiniband-and-roce — InfiniBand's design (subnet manager, LIDs, credit-based lossless links), RoCEv1 vs RoCEv2 (UDP 4791, routable), iWARP, why Ethernet is winning AI back-ends, Ultra Ethernet's direction; trade-offs table
7. lossless-ethernet-pfc-ecn-dcqcn — Why RoCE wants no drops (go-back-N recovery), PFC pause per priority, headroom buffers, ECN marking thresholds (WRED), CNPs, DCQCN rate reduction and recovery traced, DSCP and traffic classes, a RoCE packet's QoS fields
8. when-lossless-goes-wrong — Congestion spreading, PFC storms and head-of-line blocking, PFC deadlock with a cyclic buffer dependency, the PFC watchdog, incast at scale; the counters to watch (ECN marks, CNPs, pause frames, out-of-sequence, retransmits) and how host and switch counters tell different halves of the story
9. ai-fabric-topologies — Front-end, back-end, storage and management networks; rail-optimised designs; scaling to tens of thousands of GPUs; adaptive routing and packet spraying (Spectrum-X style) beyond ECMP; SuperNICs and DPUs; failure handling when one link stalls an entire job
10. tuning-and-benchmarking-rdma — From fresh install to line rate: perftest (ib_write_bw, ib_send_lat), nccl-tests and bus bandwidth, MTU, NUMA and PCIe placement, IRQ affinity, GPUDirect RDMA checks; reading results and spotting the bottleneck

Module `08-operating-fabrics` "Operating fabrics: automation, telemetry and troubleshooting" (prereq: fabric-networking/fabric-architecture)
1. network-automation-and-source-of-truth — Why automation (thousands of devices, human error as the top cause of outages), the intent loop (source of truth, templates, rendered config, diff against running, apply, verify), merge vs replace semantics and why deletions are the hard part, drift detection, idempotency
2. configuration-apis — CLI scraping vs APIs; NETCONF and YANG (candidate datastore, lock, commit, confirmed commit); gNMI Get/Set/Subscribe and OpenConfig models; NVUE's REST and revision model; SONiC's Redis databases and config replace; transactional change across many devices
3. telemetry-and-observability — SNMP polling vs streaming telemetry (gNMI dial-in and dial-out), sFlow and IPFIX, syslog and events, the counters that matter, in-band telemetry and per-drop reasons (What Just Happened), cardinality and storage costs, where collectors live (data network for volume, out-of-band for heartbeats)
4. active-measurement — What ping and traceroute can and cannot tell you, TWAMP, synthetic probes with varied 5-tuples to cover every ECMP path, pingmesh-style reachability matrices, host-side signals (TCP retransmits, RDMA counters), turning probes into localisation
5. the-troubleshooting-method — Scope first (one user or many, one site or several), then reachability, capacity, and the host; worked cases: latency up from 10 to 50 ms across an EVPN fabric, a device silently dropping packets, telemetry gone quiet (dead or congested?), RoCE job slowdowns
6. safe-change-and-maintenance — The procedure shape (pre-check, drain, validate, work, restore, validate), costing out a spine, canaries and blast-radius batching, rollback triggers, pre-change validation and network modelling (Batfish-style), change-aware monitoring, audit trails
7. incidents-and-what-they-teach — Case studies told end to end: the clock-jump purge storm, maintenance in the wrong order, duplicated route targets, a gray-failing optic, a PFC storm; plus public outages (the 2021 Facebook backbone withdrawal); what each one says a platform should detect

Module `09-the-network-interview` "The network-org interview" (prereq: fabric-networking/bgp-in-the-real-world)
1. explaining-a-network — The two-minute "tell us about the network you run" answer: structure (scale, intra-site fabric, inter-site design, underlay, overlay, edges, your part), the one-story pattern that ties fabric, protocols, a packet walk and a failure together, saying "I don't know that detail" and pivoting to the software side
2. packet-walk-drills — The classic walks with model answers and the common slips: laptop to website, VXLAN across a fabric, can't ping the gateway, latency jumped, adjacency down, two ISPs; how to name the layer at every step
3. bgp-and-fabric-question-bank — Rapid-fire questions a principal network engineer asks (states, attributes, best path, reflectors, IS-IS vs eBGP, MPLS vs VXLAN, ECMP, BFD, RoCE congestion) with crisp answers and the follow-up each one invites
4. designing-network-software — System design for network organisations: a fabric visibility platform, a config-as-code pipeline, fleet lifecycle and remediation; the network design skeleton (inventory, intent, telemetry, change, failure modes), scale numbers, and what network engineers push back on

Practice problems for this track (list `network-practice`, also in `ascend-150`): longest-prefix-match (m, trie), ip-in-subnet (e, bit-manipulation), summarize-routes (m, bit-manipulation), bgp-best-path (m, greedy), spf-next-hops (m, shortest-path), unresolvable-next-hops (m, graph), blast-radius (m, graph), routing-loop-detect (m, graph), mac-learning-switch (m, design), flow-table-ttl (m, design), top-k-flows (m, heap), config-drift (m, hash-map)

## Phase 6 — AI, modern tooling & senior craft

### Track `11-ai-and-llms` → slug `ai-and-llms` "AI, LLMs & RAG" (icon: brain)

Module `01-ml-foundations` "Machine learning foundations" (prereq: foundations/math-for-engineers)
1. what-a-model-is — Functions, parameters, loss, gradient descent, worked linear regression
2. neural-networks — Neurons, layers, activations, forward pass, backprop intuition with numbers
3. training-and-generalisation — Train/val/test, overfitting, regularisation, evaluation metrics
4. classical-ml-you-should-know — Trees/forests/boosting, kNN, k-means, logistic regression, when not to use deep learning
5. embeddings-and-similarity — Vectors, cosine similarity, learned embeddings, nearest-neighbour search
6. vector-search-internals — Brute force vs IVF vs HNSW vs product quantisation, recall/latency/memory trade-offs, filtered search, index build and update costs, pgvector vs dedicated stores

Module `02-how-llms-work` "How LLMs work" (prereq: ai-and-llms/ml-foundations)
1. tokenization — BPE, vocabularies, why tokens matter for cost and behaviour
2. the-transformer — Attention, multi-head, MLP, residuals, positional encoding; walk through one block
3. generation-and-sampling — Next-token prediction, temperature, top-p, beam search, stopping
4. context-windows-and-kv-cache — Why context is quadratic, KV cache, long-context tricks
5. training-llms — Pretraining, SFT, RLHF/DPO, scaling laws, data
6. capabilities-and-failure-modes — Hallucination, reasoning, tool use, evaluation, what to trust
7. inference-serving — Batching, quantisation, speculative decoding, latency/cost engineering

Module `03-building-with-llms` "Building with LLMs" (prereq: ai-and-llms/how-llms-work)
1. prompt-engineering-that-works — Structure, examples, constraints, system prompts, what does not work
2. structured-outputs-and-tool-use — JSON schemas, function calling, agent loops, validation
3. retrieval-augmented-generation — Chunking, embeddings, vector DBs, hybrid search, reranking, evaluation
4. agents — Planning, memory, tools, MCP, guardrails, when agents are the wrong tool
5. evals-and-observability — Building eval sets, LLM-as-judge, regression testing prompts, tracing
6. llm-security — Prompt injection, data exfiltration, sandboxing, least privilege for tools
7. llm-system-design — Designing a docs chatbot and a coding copilot: latency, cost, caching, budgets (this app's coach as a case)

### Track `12-ai-assisted-engineering` → slug `ai-assisted-engineering` "AI-Assisted Engineering" (icon: sparkles)

Module `01-tools-and-workflows` "Tools and workflows"
1. the-landscape — Claude Code, OpenAI Codex, GitHub Copilot, Cursor, Gemini CLI: what each is good at
2. agentic-coding-workflow — Plan → implement → verify loops, scoping tasks, reviewing diffs
3. writing-effective-specs — Task specs, CLAUDE.md/AGENTS.md, constraints, acceptance criteria
4. context-management — What to give the model, repo maps, memory files, avoiding context rot
5. mcp-and-integrations — MCP servers, tool permissions, connecting to your infra safely
6. verifying-ai-code — Tests, property checks, reading generated code critically, security review
7. ai-tool-security-and-policy — Secrets, data handling, licensing, what to never paste

Module `02-senior-engineering-with-ai` "Senior engineering with AI"
1. ai-in-design-and-review — Design docs, code review, ADRs with AI assistance
2. ai-assisted-debugging-and-incidents — Log analysis, hypothesis generation, guardrails on prod actions
3. learning-without-atrophy — Using AI to learn deeper, not shallower; deliberate practice
4. the-ai-native-interview — How companies evaluate AI-assisted coding; what to demonstrate (this app's assisted mock interview)
5. what-to-still-do-by-hand — Skills that must stay sharp and why

### Track `13-senior-craft` → slug `senior-craft` "Senior Engineer Craft" (icon: briefcase)

Module `01-software-craft` "Software craft"
1. architecture-and-boundaries — Layers, dependency direction, hexagonal architecture; this app's core/api split
2. api-and-error-design — Contracts, error taxonomies, pagination, versioning, this app's AppError
3. testing-strategy — Pyramid, contract tests, property-based tests, test data, flaky tests
4. security-fundamentals — OWASP top 10, authn/authz, sessions vs JWTs, CSRF, secrets; this app's choices
5. ci-cd-and-deployment — Pipelines, environments, blue/green, canary, rollbacks, migrations in deploys
6. containers-and-infrastructure-as-code — Docker, images, Kubernetes basics, Terraform, GitOps
7. observability-in-code — Structured logs, metrics, tracing, request IDs (this app)
8. documentation-and-adrs — READMEs, ADRs, runbooks, writing for future engineers
9. authentication-and-authorization — OAuth 2 flows and PKCE, OIDC, sessions vs JWTs in depth, refresh tokens and revocation, RBAC/ABAC, SSO/SAML basics, key rotation

Module `02-languages-for-senior-engineers` "Languages"
1. rust-essentials — Ownership, borrowing, lifetimes, traits, enums, async; reading this app's backend
2. go-essentials — Goroutines, channels, interfaces, errors, when Go wins
3. typescript-deep-dive — Type system, generics, narrowing, discriminated unions, this app's frontend
4. python-idioms-for-interviews — Data structures, comprehensions, itertools, gotchas, performance
5. jvm-essentials — Memory model, GC, concurrency utilities, why it matters at Netflix
6. choosing-an-interview-language — Trade-offs, what interviewers expect, switching languages safely

Module `03-technical-leadership` "Technical leadership"
1. what-senior-means — Scope, ambiguity, ownership, leverage; the ladders at FAANG and Netflix
2. leading-without-authority — Influence, alignment, driving decisions, disagreement
3. code-review-as-mentorship — Reviewing for design, teaching through review, tone
4. design-docs-and-rfcs — Structure, alternatives, decision records, gathering feedback
5. incidents-and-postmortems — Incident command, communication, blameless postmortems, action items
6. estimation-planning-and-prioritisation — Breaking down work, risk, saying no, roadmaps
7. cross-team-and-organisational-impact — Platforms, standards, working with product and leadership

Module `04-getting-the-job` "Getting the senior job"
1. the-faang-loop — Stages, what each round measures, how decisions are made, hiring committees
2. behavioral-interviews-for-seniors — STAR+, story bank, senior-level stories, follow-up handling
3. netflix-culture-and-interviews — Freedom & responsibility, keeper test, senior-only hiring, what the loop looks like
4. resume-and-screens — Senior resumes, recruiter screens, phone screens, referrals
5. negotiation — Levelling, compensation structures, negotiating an offer
6. the-first-90-days — Landing as a senior, building trust, early wins, avoiding traps

### Track `14-case-study-ascend` → slug `case-study-ascend` "Case Study: How Ascend Is Built" (icon: shield, phase 6)
Walks through this repository as a production reference. Every lesson cites real files and line-level
patterns, explains the alternatives that were rejected, and ends with "what we would change at 100x".

Module `01-the-system` "The system end to end" (prereq: senior-craft/software-craft)
1. tour-of-the-repository — Layout, the core/api boundary, how to read an unfamiliar codebase in an hour
2. anatomy-of-a-request — Middleware order, extractors and per-request caching, thin routes, AppError to HTTP
3. the-content-engine — Content as code, include_dir, block extraction, answer stripping, validation as CI, ETags, search
4. authentication-and-security — Argon2id, hashed opaque sessions, timing, layered CSRF, CSP, rate limiting, secrets
5. data-and-migrations — Schema walk-through, composite keys, single-statement upserts, cascades, append-only migrations

Module `02-product-systems` "Product systems" (prereq: case-study-ascend/the-system)
1. building-the-ai-coach — The typed Anthropic client, SSE streaming through a channel, prompt caching order, budgets
2. designing-mock-interviews — Solo vs assisted, transcripts, JSON-schema rubrics, locking the coach
3. running-code-in-the-browser — Web Workers, Pyodide, the test harness, time limits by termination, trust model
4. the-visualisation-engine — Frames as snapshots, pure generators, the DSL families, testing 250 animations

Module `03-shipping` "Shipping and operating" (prereq: case-study-ascend/product-systems)
1. testing-the-system — Unit, API integration against real Postgres, Vitest, Playwright, validators that execute content
2. build-and-deploy — Multi-stage Docker with cargo-chef, distroless, infrastructure as code, health-gated rollouts
3. what-we-would-change-at-scale — The scaling roadmap, the known weaknesses, and a design review of this codebase

## Electives — Languages

Elective tracks (`elective: true`) stay out of the phases above: a learner enrols in one from the roadmap.
They are for an engineer who is already fluent in one language (Python is the assumed starting point) and
wants to write another the way its community does, not for a first language. The two essentials lessons in
`senior-craft/languages-for-senior-engineers` are the entry point; these tracks start where they stop.

Every lesson follows one spine: the habit a Python engineer brings and what it turns into when transliterated;
the idiom and the mechanism that makes it the natural shape; what the community settled on, citing the canon
(Rust: the Rust API Guidelines, clippy's lint documentation, the standard library's own conventions; Go:
Effective Go, Go Code Review Comments, the Google Go style guide), and where the community still disagrees;
when to break the rule; what a reviewer flags. Exercises compile and run for real (`languages: [rust]` or
`[go]`, graded by the test file, the compiler's warnings and the linter): fix code that does not compile or
has a bug, or make working but unidiomatic code idiomatic while the tests stay green. Quizzes ask the learner
to predict (does this compile, what does it print) and to review (which line would a senior reviewer flag).
Each track ends in a capstone built on the learner's own machine, where threads, sockets, a real database,
the race detector and a profiler exist; the two capstones implement the same service so the idioms can be
compared.

### Track `16-rust` → slug `rust` "Rust, Idiomatically" (icon: code, elective)

Module `01-ownership-in-practice` "Ownership as API design"
1. from-python-to-ownership — What transliterated Python looks like in Rust (clone everywhere, index loops, `Rc<RefCell<_>>` by reflex) and the shift that replaces it: who owns, who borrows, who may mutate
2. borrowing-in-signatures — `&str` vs `String`, `&[T]` vs `&Vec<T>`, `impl AsRef`/`Into`, taking ownership on purpose, `Cow`, what a signature promises its caller
3. iterators-over-indices — Iterator chains vs index loops, `iter`/`iter_mut`/`into_iter`, laziness and `collect`, when a `for` loop reads better, the zero-cost claim measured
4. structs-that-hold-borrows — Lifetimes on structs, owned vs borrowed data models, the self-referential trap, indices and arenas, when to own instead
5. shared-ownership-and-interior-mutability — `Rc`/`Arc`, `Cell`/`RefCell`/`Mutex`/`RwLock`, graph-shaped data, the `Arc<Mutex<everything>>` smell
6. the-clone-budget — When `clone` is the right answer, `Copy` vs `Clone`, cheap clones (`Arc`, `Bytes`), finding accidental copies, the clippy lints that catch them

Module `02-errors-and-types` "Errors and types that carry meaning"
1. errors-as-values — `Result` and `Option` against exceptions, `?` and `From`, what a panic is for, an `unwrap`/`expect` policy a team can hold
2. library-errors-with-thiserror — An error enum shaped by what callers can do, `#[from]` and `source` chains, `Display` conventions, `#[non_exhaustive]`, not leaking a dependency's error type
3. application-errors-with-anyhow — `anyhow::Result` and `.context()`, where the library/binary boundary sits, downcasting, reports and backtraces, the eyre and snafu alternatives
4. errors-at-the-boundary — Mapping domain errors to HTTP with `IntoResponse` (this app's `AppError`), logging once, not leaking internals, retryable vs permanent
5. make-illegal-states-unrepresentable — Enums over flags, newtypes, parse-don't-validate with `TryFrom`, typestate builders, the `Option<bool>` smell

Module `03-traits-and-api-design` "Traits and API design"
1. traits-generics-and-dyn — Static vs dynamic dispatch, what monomorphisation costs, `impl Trait` in arguments and returns, dyn compatibility, when `Box<dyn Trait>` wins
2. the-standard-traits — `Debug`, `Display`, `Clone`, `PartialEq`/`Eq`/`Hash`, `Ord`, `Default`, `From`/`TryFrom`, `AsRef`, `FromStr`, `Iterator`; a derive policy; the orphan rule and newtypes
3. the-api-guidelines — Naming (`as_`/`to_`/`into_`), constructors and builders, `#[must_use]`, sealed traits, generic vs concrete parameters; the Rust API Guidelines as a review checklist
4. modules-visibility-and-semver — Module layout, `pub(crate)`, re-exports as a facade, cargo features, what counts as a breaking change
5. closures-and-function-traits — `Fn`/`FnMut`/`FnOnce`, capture modes and `move`, returning closures, callbacks vs traits
6. macros-and-when-not-to — `macro_rules!`, derive and attribute macros from the consumer's side, what macros cost (compile time, error messages), reaching for generics first

Module `04-concurrency-and-async` "Concurrency and async"
1. fearless-concurrency-for-real — `Send` and `Sync` as a compile-time proof, threads and scoped threads, channels vs `Arc<Mutex<_>>`, rayon for data parallelism
2. the-async-mental-model — Futures as lazy state machines, `.await` points, executors and tokio's runtime flavours, against asyncio and goroutines
3. tasks-cancellation-and-structured-concurrency — `spawn` and `JoinSet`, `select!`, cancellation is drop, cancel safety, timeouts, `CancellationToken`, graceful shutdown
4. shared-state-in-async — `std::sync::Mutex` vs `tokio::sync::Mutex`, guards across `.await`, actors over channels, `watch` and `broadcast`
5. backpressure-and-blocking — Bounded channels, semaphores, `spawn_blocking`, CPU-bound work on a runtime, streams and `buffer_unordered`
6. async-traits-and-lifetimes — `async fn` in traits, `Send` bounds, why spawned tasks need `'static`, `Pin` in practice, boxing futures

Module `05-services-in-rust` "Building services: the tokio stack"
1. axum-and-tower — Handlers and extractors, state, routers, middleware as tower layers, error responses; this app's routes
2. serde-in-depth — Derive attributes, enum representations, validating at the boundary, borrowed deserialisation, custom (de)serialisers
3. databases-with-sqlx-and-seaorm — Pools, checked queries vs an ORM, transactions, migrations, N+1, testing against a real Postgres
4. configuration-and-startup — Typed configuration, secrets, start-up order, health checks, graceful shutdown
5. observability-with-tracing — Spans and structured fields, `#[instrument]`, OpenTelemetry, metrics, reporting errors once
6. testing-rust-services — Unit vs integration test layout, handler tests with `oneshot`, fakes over mocks, property tests, snapshot tests

Module `06-tooling-and-production` "Tooling, performance and production"
1. cargo-workspaces-and-features — Workspace layout, feature unification, build times, lockfiles and MSRV, auditing dependencies
2. clippy-rustfmt-and-ci — Lint levels and configuration, the warnings-are-errors policy, which pedantic lints teams adopt, doc tests, a CI recipe
3. performance-and-profiling — Release profiles, allocation, criterion, flamegraphs, bounds checks and inlining, measuring before optimising
4. unsafe-and-ffi — What `unsafe` permits and what it does not, soundness, safety comments, Miri, keeping unsafe behind a safe interface
5. shipping-binaries — Static linking, container images, cross-compilation, panic strategy, binary size

Module `07-capstone` "Capstone: a job queue in production Rust" (on the learner's machine: `capstones/` holds
the specification, the conformance suite, and a starter and a reference with axum, sqlx on Postgres and tracing)
1. the-brief — The contract, the setup, the five milestones, how to use the reference, what done means
2. domain-and-errors — Milestone 1: the job state machine, limits as types, backoff and the error type, with no I/O
3. the-http-api — Milestone 2: every endpoint on an in-memory store, extractors, one place that maps errors, `oneshot` tests
4. the-postgres-store — Milestone 3: migrations, transactions, `SKIP LOCKED` claims, idempotency keys, a timeout on every query
5. the-worker-and-shutdown — Milestone 4: bounded concurrency, heartbeats, cancellation, graceful shutdown of both binaries
6. production-readiness — Milestone 5: logs, metrics, configuration, readiness, a small image, a load test and a profile

### Track `17-go` → slug `go` "Go, Idiomatically" (icon: terminal, elective)

Module `01-the-go-way` "The Go way"
1. from-python-to-go — What transliterated Python looks like in Go (class hierarchies, exceptions by `panic`, getters, clever one-liners) and the stance that replaces it: explicit, plain, formatted by `gofmt`
2. zero-values-and-composite-types — Useful zero values, structs, slice and map mechanics (aliasing, `append` growth, nil vs empty), `make` vs literals, what a copy copies
3. methods-and-interfaces — Value vs pointer receivers, method sets, implicit satisfaction, small interfaces defined by the consumer, "accept interfaces, return structs", the nil-interface trap
4. composition-over-inheritance — Embedding, constructors, functional options, why Go has no getters by default
5. packages-and-naming — Package design, naming without stutter, `internal/`, project-layout folklore, import cycles, modules

Module `02-errors-and-types` "Errors and types"
1. errors-are-values — `if err != nil` as control flow, wrapping with `%w`, `errors.Is` and `errors.As`, sentinel vs typed vs opaque errors, handling an error once, message conventions
2. panics-defer-and-cleanup — `defer` order and cost, `recover` at a boundary, when a panic is right, `errors.Join`, closing resources
3. generics-in-practice — Type parameters and constraints, when generics pay and when an interface is better, `slices`/`maps`/`cmp`, iterators with `iter.Seq`
4. designing-types — Enumerations with `iota`, avoiding `any`, struct tags, constructors that validate, unexported fields

Module `03-concurrency` "Concurrency the Go way"
1. goroutine-lifetimes — Every goroutine has an owner and a way to stop; leaks and how they look in production; `sync.WaitGroup`; who closes a channel
2. channels-and-select — Unbuffered vs buffered semantics, `close` and `range`, nil channels, `select` with timeouts and `default`, pipelines and fan-in/fan-out
3. context-and-cancellation — Propagation rules (first parameter, never stored), deadlines and timeouts, `WithCancelCause`, values used sparingly, honouring cancellation in loops and I/O
4. errgroup-and-bounded-parallelism — `errgroup.WithContext` and `SetLimit`, worker pools vs a semaphore, first-error cancellation, collecting results, `singleflight`
5. sharing-memory-safely — When a mutex beats a channel, `RWMutex`, `atomic`, `sync.Once`, copying locks, what the race detector finds and what it cannot
6. concurrency-in-production — Timeouts everywhere, backpressure and rate limiting, graceful shutdown, tickers, reading a goroutine dump

Module `04-services-in-go` "Building services: the standard library first"
1. net-http-done-right — `http.Handler`, `ServeMux` method and wildcard patterns, middleware, server timeouts, graceful shutdown, when to reach for chi
2. json-and-apis — `encoding/json` traps (zero values, `omitempty`, unknown fields, numbers), validating requests, error responses
3. databases-with-database-sql-pgx-and-sqlc — The pool, contexts and transactions, pgx, sqlc against ORMs, migrations
4. configuration-logging-and-observability — Flags and environment, `log/slog`, OpenTelemetry, metrics, pprof endpoints
5. structure-and-dependency-injection — Wiring in `main`, a testable `run` function, constructors over frameworks, interfaces at the seams

Module `05-testing-and-tooling` "Testing and tooling"
1. table-driven-tests — `testing` idioms, subtests, `t.Helper` and `t.Cleanup`, `cmp.Diff`, golden files, the assertion-library debate
2. testing-with-dependencies — Fakes over mocks, `httptest`, time under test, containers for integration tests
3. fuzzing-benchmarks-and-profiling — `go test -fuzz`, benchmarks and `benchstat`, CPU and heap profiles, the execution tracer
4. vet-staticcheck-and-ci — `gofmt` and `goimports`, `go vet`, staticcheck, golangci-lint, `govulncheck`, module hygiene, a CI recipe

Module `06-performance-and-production` "Performance and production"
1. memory-and-the-garbage-collector — Escape analysis, allocation, `GOGC` and `GOMEMLIMIT`, containers, `sync.Pool`
2. the-scheduler-in-production — G, M and P under load, `GOMAXPROCS` and cgroups, blocking system calls, latency tails
3. shipping-go-binaries — Static binaries, cross-compilation, build tags, version stamping, small images, `go:embed`
4. reading-and-reviewing-go — A review checklist drawn from Go Code Review Comments and the Google style decisions; reading a large Go codebase

Module `07-capstone` "Capstone: a job queue in production Go" (on the learner's machine: `capstones/` holds
the specification, the conformance suite, and a starter and a reference with `net/http`, pgx on Postgres and `slog`)
1. the-brief — The contract, the setup, the five milestones, how to use the reference, what done means
2. domain-and-errors — Milestone 1: the job state machine, validation, backoff and the error taxonomy, with no I/O
3. the-http-api — Milestone 2: every endpoint on an in-memory store, strict decoding, one place that maps errors, `httptest`
4. the-postgres-store — Milestone 3: migrations, transactions, `SKIP LOCKED` claims, idempotency keys, a deadline on every query
5. the-worker-and-shutdown — Milestone 4: bounded concurrency, heartbeats, cancellation, graceful shutdown of both binaries
6. production-readiness — Milestone 5: logs, metrics, configuration, readiness, a small image, a load test and a profile

## Practice problems — the Ascend 150

Lists: `core-75` (a subset) and `ascend-150`. Patterns must match the
`pattern:` slugs above. Difficulty in parentheses; `*` marks core-75.

hash-map: two-sum* (e), contains-duplicate* (e), valid-anagram* (e), group-anagrams* (m), top-k-frequent* (m), encode-decode-strings (m), product-except-self* (m), longest-consecutive-sequence* (m), valid-sudoku (m), first-missing-positive (h)
two-pointers: valid-palindrome* (e), two-sum-sorted (m), three-sum* (m), container-with-most-water* (m), trapping-rain-water (h), remove-duplicates-sorted (e), move-zeroes (e), sort-colors (m)
sliding-window: best-time-to-buy-sell* (e), longest-substring-no-repeat* (m), longest-repeating-replacement* (m), permutation-in-string (m), minimum-window-substring* (h), sliding-window-maximum (h), max-consecutive-ones-iii (m)
stack: valid-parentheses* (e), min-stack* (m), evaluate-rpn (m), generate-parentheses* (m), daily-temperatures (m), car-fleet (m), largest-rectangle-histogram (h), decode-string (m)
monotonic-stack: next-greater-element (e), remove-k-digits (m)
binary-search: binary-search-basic (e), search-2d-matrix (m), koko-eating-bananas (m), find-min-rotated* (m), search-rotated* (m), time-based-kv (m), median-two-sorted (h), first-bad-version (e), sqrt-x (e)
linked-list: reverse-linked-list* (e), merge-two-sorted-lists* (e), reorder-list* (m), remove-nth-from-end* (m), copy-random-list (m), add-two-numbers (m), lru-cache* (m), merge-k-sorted-lists* (h), reverse-nodes-k-group (h), palindrome-linked-list (e)
fast-slow-pointers: linked-list-cycle* (e), find-duplicate-number (m), middle-of-linked-list (e), happy-number (e)
tree-dfs: invert-binary-tree* (e), max-depth-binary-tree* (e), diameter-binary-tree (e), balanced-binary-tree (e), same-tree* (e), subtree-of-another (e), lowest-common-ancestor-bst* (m), validate-bst* (m), kth-smallest-bst* (m), construct-from-preorder-inorder* (m), max-path-sum* (h), path-sum-ii (m), count-good-nodes (m)
tree-bfs: level-order-traversal* (m), right-side-view (m), zigzag-level-order (m), min-depth (e), serialize-deserialize* (h)
trie: implement-trie* (m), design-add-search-words* (m), word-search-ii* (h), replace-words (m)
heap: kth-largest-stream (e), last-stone-weight (e), k-closest-points (m), kth-largest-array (m), task-scheduler (m), design-twitter (m), reorganize-string (m)
two-heaps: find-median-data-stream* (h), sliding-window-median (h)
k-way-merge: kth-smallest-sorted-matrix (m), smallest-range-k-lists (h)
backtracking: subsets* (m), combination-sum* (m), permutations (m), subsets-ii (m), combination-sum-ii (m), word-search* (m), palindrome-partitioning (m), letter-combinations (m), n-queens (h), sudoku-solver (h)
graph: number-of-islands* (m), clone-graph* (m), max-area-island (m), pacific-atlantic* (m), surrounded-regions (m), rotting-oranges (m), walls-and-gates (m), graph-valid-tree* (m), count-components (m), word-ladder (h)
topological-sort: course-schedule* (m), course-schedule-ii (m), alien-dictionary (h), minimum-height-trees (m)
union-find: redundant-connection (m), accounts-merge (m), number-of-provinces (m)
shortest-path: network-delay-time (m), cheapest-flights-k-stops (m), min-cost-connect-points (m), swim-in-rising-water (h), reconstruct-itinerary (h)
dynamic-programming: climbing-stairs* (e), min-cost-climbing-stairs (e), house-robber* (m), house-robber-ii (m), longest-palindromic-substring* (m), palindromic-substrings (m), decode-ways* (m), coin-change* (m), max-product-subarray (m), word-break* (m), longest-increasing-subsequence* (m), partition-equal-subset (m), unique-paths* (m), longest-common-subsequence* (m), best-time-cooldown (m), coin-change-ii (m), target-sum (m), interleaving-string (m), edit-distance (h), burst-balloons (h), regular-expression-matching (h), distinct-subsequences (h), longest-increasing-path (h)
greedy: maximum-subarray* (m), jump-game* (m), jump-game-ii (m), gas-station (m), hand-of-straights (m), partition-labels (m), valid-parenthesis-string (m)
intervals: insert-interval* (m), merge-intervals* (m), non-overlapping-intervals* (m), meeting-rooms* (e), meeting-rooms-ii* (m), minimum-interval-query (h)
prefix-sum: subarray-sum-equals-k (m), range-sum-query-immutable (e), find-pivot-index (e)
matrix: rotate-image* (m), spiral-matrix* (m), set-matrix-zeroes* (m), happy-number-matrix-placeholder (skip)
math: pow-x-n (m), multiply-strings (m), detect-squares (m), plus-one (e), spiral-matrix-ii (m)
bit-manipulation: single-number (e), number-of-1-bits (e), counting-bits (e), reverse-bits (e), missing-number* (e), sum-of-two-integers (m), reverse-integer (m)
design: lru-cache (listed above), time-based-kv (listed above), min-stack (listed above), design-hashmap (e), design-circular-queue (m), insert-delete-getrandom (m), kth-largest-stream (listed above)

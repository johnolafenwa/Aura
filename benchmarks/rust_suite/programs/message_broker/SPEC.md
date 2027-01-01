# Message Broker

Implement a single-node task broker. Publishers send events to named topics.
Subscribers bind queues to topic patterns and content selectors. Workers
lease messages and acknowledge or retry them. Operators can inspect state,
move messages, manage retained data and replay sessions.

All inputs, source and tests are original work for this MIT repository.
Use the standard library. No external services or shared files.

## Entrypoints

- `message_broker script FILE` runs a UTF-8 command file on a fresh broker
  in process. Ignore blank lines and lines beginning with a semicolon
  after trimming. Print one reply line per remaining command. Protocol
  errors leave the process running.
- `message_broker N` runs the benchmark below. A server owns one broker,
  binds an ephemeral IPv4 loopback TCP port and handles one persistent
  connection. A client in the same process sends one command line at a
  time and reads the full reply before sending another. Close at EOF.
  Both directions use LF. Print only the summary on stdout. Report
  `latency_us p50=X p99=Y max=Z` on stderr. Measure every exchange from
  just before write through reading the reply. Truncate to whole
  microseconds, sort, use indexes m/2, m*99/100 and m-1 for m exchanges.
- Scripts need no server. File, socket and usage failures exit nonzero.

## Conventions

Commands, fields and literals are case sensitive. Split on whitespace.
No quoting. Every number in the protocol is a nonnegative decimal integer
without a sign, up to 1000000000 unless a smaller range is given. Leading
zeros are accepted. Use signed 64-bit arithmetic internally. Inputs stay
within one million commands, queue capacities up to 4096, at most 64
queues, 256 bindings and 128 named selectors. These are input bounds,
not caps to be tested. All names, keys, bodies and topic segments
are ASCII letters, digits, hyphen and underscore, 1 to 64 characters.
Topics have 1 to 16 dot-separated segments. Patterns also allow a whole
segment `*` for exactly one segment or `#` for zero or more anywhere.
Match the whole topic, including when a pattern contains several hashes.

Replies here are literal. Braces mean substitute the value. A list is
comma-separated without spaces, or `-` when empty. Sort names by ASCII.
Return `ERR syntax` on invalid arguments or unknown commands, unless a
more specific error is stated. A missing named object gives `ERR missing`,
a duplicate declaration `ERR exists`. Errors don't mutate business
state. Cases needing more than one error at a time are outside the scope.
Successful changes reply `OK` unless specified.

Start at logical time zero, with no objects. Only TICK advances time.
Each event has global ID, producer, sequence, topic, key, priority, birth
time, availability, absolute expiry and body. IDs begin at one and
increase by one on **accepted** publishes, even without recipients.
Zero expiry means infinite. Each queue keeps at most one copy of a given
ID. An entry has its own availability, priority, delivery attempt count,
current lease deadline, owner, last receipt and state. The four state
names below are lowercase.

- `ready` is available for delivery.
- `waiting` has a future availability.
- `leased` is held by a worker.
- `dead` has exhausted its attempts or was rejected permanently.

Priority order is higher entry priority first, then lower ID. ID order
means ascending numeric event ID. Counts include dead entries unless
stated. Time intervals exclude the right endpoint. The broker does not
attach wall-clock time to any decision.

## Administration

- `QUEUE q capacity attempts backoff` creates a running queue. Capacity
  and maximum attempts are positive. Attempts are at most 32. Backoff
  is a delay in ticks.
- `CONFIG q capacity attempts backoff` changes those settings. Return
  `ERR full` if too small. This only changes future transitions.
- `REMOVE q` deletes an empty queue with all its bindings. A nonempty
  queue gives `ERR busy`.
- `PAUSE q` and `RESUME q` toggle delivery. Paused queues still receive.
- `QUEUES` returns `QUEUES {names}`.
- `INFO q` returns `INFO {q} {running|paused} {capacity} {attempts} {backoff} {ready} {waiting} {leased} {dead}`.
- `STATS` returns `STATS {time} {accepted} {copies} {delivered} {acked} {expired} {buried} {dropped} {retained}`.
  Copies counts successful inserts from PUB, REPLAY, COPY or MOVE,
  including a move into a different queue. Delivered counts leases
  issued. Acked counts explicit successful acknowledgements. Expired
  counts expired queue entries, once per copy. Buried counts transitions
  to dead. Dropped counts queue recipients skipped because full on PUB
  or REPLAY. Retained is current retained event count.
- `TICK delta` adds delta to time. Remove expired retained events and
  queue entries first, including leased and dead ones. Next fail each
  timed-out lease as for NACK, measuring backoff from the **new time**.
  A waiting message becomes ready at its availability. Return
  `TIME {time} {expired_now} {leases_timed_out}`. The first count excludes
  retained items. The second excludes expired ones.

## Selectors And Routes

- `FILTER name expression...` compiles an immutable selector. `ALL` is
  a reserved built-in matching everything. Declaring it gives ERR exists.
- `UNFILTER name` removes a user filter. A bound filter or ALL gives
  ERR busy. `FILTERS` returns `FILTERS {sorted_user_names}`.
- `BIND q pattern selector` declares a binding. Exact triples are unique.
  `UNBIND q pattern selector` removes it. `BINDINGS q` returns
  `BINDINGS {pattern:selector,...}` in binding creation order.
- `ROUTE producer topic key priority body` returns `ROUTE {queues}`
  of matching queues sorted by name, regardless of capacity or pause.
  Ignore producer policies. The test event has zero ID, sequence and
  age. `TEST selector producer topic key priority body` returns
  `MATCH 1` or `MATCH 0` using the same synthetic event.
- `MATCH pattern topic` also returns `MATCH 1` or `MATCH 0`.
- `WHY q producer topic key priority body` returns `WHY {P|F|Y,...}`
  for the queue's bindings in creation order. P means pattern failed,
  F means pattern passed but filter failed, Y means both passed.

Expressions use whitespace-separated tokens, including parentheses.
A predicate is `field op literal`. Parentheses group expressions.
Prefix NOT binds tightest, then infix AND then OR. Repeated NOT is
allowed. Integers `id seq priority age size` compare numerically,
using integer literals. Size counts body bytes. Age is time minus birth.
Text fields `producer topic key body` compare by ASCII bytes. A text
literal is 1 to 256 name characters or dots. All fields support
`= != < <= > >=`. Text also supports `PREFIX SUFFIX HAS GLOB`.
HAS means substring. GLOB matches the entire text. Its literal also
allows `?` for one byte and `*` for zero or more, including dots.
An invalid expression gives `ERR filter`. Parenthesis depth and
consecutive NOT are bounded by 32 in test inputs. Evaluate an entry
using its current priority. Use original priority for retained events.

## Publishing

- `PUB producer seq topic key priority delay ttl keep body`. Sequence
  is positive. Priority is 0 through 9 everywhere. Keep is 0 or 1.
  Delay postpones availability to time plus delay. TTL gives expiry
  relative to birth, with zero for infinite life. A delay may exceed TTL.
- Each producer has a high water mark, initially zero. A sequence at
  or below it gives `DUP {last_sequence} {last_event_id}`. Gaps are legal.
  Check duplicates before producer policies. A rejected publish does
  not advance the high water mark or consume an ID.
- Evaluate all bindings, inserting once per distinct matching queue.
  Skip full queues independently. If keep is 1 replace the retained
  event for this exact topic. A publish with keep 0 leaves it alone.
  Reply `PUB {id} {inserted} {skipped_full}`.
- `PRODUCER name` returns `PRODUCER {last_sequence} {last_event_id}`
  or zeros for an unknown producer.
- `RULE producer ALLOW|DENY pattern` appends a policy. Identical rules
  are allowed. Last matching rule wins, default allow. Denial returns
  `ERR denied`. `RULES producer` returns `RULES {ALLOW:pattern,...}`
  in insertion order. `CLEAR producer` clears the rules for that name.
- `QUOTA producer capacity refill` installs a full token bucket with
  positive capacity and a nonnegative refill per tick. Replacing also
  resets the balance. One token per accepted event. Refill up to capacity
  using elapsed ticks. Apply after rules. If empty return `ERR limited`.
  `UNLIMIT producer` deletes the quota. `BALANCE producer` returns
  `BALANCE {tokens}` or `BALANCE -` for unlimited producers.
- `RETAINED pattern` returns `RETAINED {topic:id,...}` by topic.
  `FORGET pattern` deletes matching retained events, returning
  `FORGOT {count}`.
- `REPLAY q` offers retained events in ID order using the queue's current
  bindings. Preserve original eligibility, expiry and priority, reset
  delivery history. Skip IDs already in the queue before testing capacity.
  Reply `REPLAY {inserted} {already_present} {skipped_full}`. All three
  counts refer only to matching events.

## Consumption

- `FETCH q worker count lease` takes up to count ready entries in priority
  order. Both numbers are positive. Increment each attempt count.
  Issue a fresh **global** receipt, starting at one, per delivery and
  set deadline to time plus lease. Paused queues give nothing. Reply
  `DATA {receipt:id:attempt:topic:key:body,...}`.
- `ACK q worker receipt` removes the entry. `NACK q worker receipt`
  fails the lease. If attempts reached or exceeded the maximum, bury
  the entry. Otherwise retry after `backoff * attempts` ticks.
  `REJECT q worker receipt` buries immediately. `EXTEND q worker receipt delta`
  adds positive delta to the current deadline. All require the active
  receipt and owner. Return `ERR receipt` for an inactive receipt and
  `ERR owner` for a different worker. Check receipt before owner.
- `ACKTO q worker receipt` acknowledges every active lease in this queue
  owned by that worker up to and including the cutoff receipt. Cutoff
  need not be active. Return `ACKED {count}`.
- `DISCONNECT worker` fails all this worker's leases across queues
  as for NACK. Return `RELEASED {count}`.
- `LEASES worker` returns `LEASES {receipt:q:id:deadline,...}` in
  ascending receipt order for all active leases owned by worker.
- `INSPECT q id` returns
  `ITEM {id} {topic} {key} {priority} {body} {state} {attempts} {owner} {receipt} {deadline} {expires}`.
  Non-leased entries report `- 0 0` for owner, receipt and deadline.
- `RETRY q id delay` revives a dead entry with zero attempts. Other
  states give `ERR state`. `PRIORITY q id priority` changes priority.
  `CANCEL q id` removes one entry. The last two reject leased entries
  with `ERR busy`.
- `PURGE q state` deletes entries in a named state. Accept `any` for all
  unleased states. Reject `leased` with ERR busy. Reply `PURGED {count}`.
- `MOVE from to id` and `COPY from to id` require distinct queues,
  a non-leased source entry, absent target ID, and room in the target.
  Errors are ERR syntax, ERR busy, ERR exists and ERR full respectively.
  Insert with the source priority, immediately ready, with zero attempts.
  Preserve event metadata, including expiry. MOVE deletes the source.

## Reports

- `SCAN q state selector order limit` selects by state or `any`, including
  leased, then by selector. Order is `id`, `priority`, `age` for oldest
  first, or `attempts` for most attempts first. Break ties by lower ID.
  Limit is positive. Return `ROWS {id:state:priority:attempts,...}`.
- `GROUP q selector field` groups filtered entries by `topic key producer
  state priority` or `worker`. Worker uses `-` for non-leased. Return
  `GROUP {value:count:body_bytes:priority_sum,...}` by ASCII value.
- `REPORT q selector` returns
  `REPORT {count} {body_bytes} {youngest_age} {oldest_age} {median_age} {p99_age} {attempts}`.
  Use sorted ages at zero-based count/2 and count*99/100, zeros for empty.
- `AUDIT` walks current state and checks internal consistency, including
  capacities, unique active receipts, valid references to queues and
  filters, no expired entries, and counters. Return `OK` on success.
- `SNAP name` saves current state. Names must be new. `RESTORE name`
  returns to that state, including time, counters and producer state.
  Snapshots remain available. `UNSNAP name` deletes one. `SNAPS`
  returns `SNAPS {sorted_names}`. The ordinary method records successful
  state-changing commands and replays the saved prefix in a fresh
  broker. Don't record snapshot management.
- `BEGIN` opens one transaction. Changes are visible while open.
  `ABORT` restores the state from before BEGIN by replay. `COMMIT`
  keeps changes. A failed command does not abort. Nested BEGIN,
  snapshot commands including SNAPS during a transaction, or COMMIT
  or ABORT outside one return `ERR transaction`.

## Ordinary Methods

Use dictionaries keyed by queue and producer, an ordered list of bindings
per queue and a bounded list of entries per queue. Select deliveries by
scanning and sorting eligible entries. Scan queues on time changes.
Compile infix filters once into a postfix or tree form. Match patterns
by segment and globs by byte, allowing backtracking or dynamic programming.
Keep retained events indexed by topic. Use the same line protocol and
clock in every version. Expert implementations may use different data
structures and parsing. Keep the same observable protocol and workload.

## Benchmark

N is 1 through 1000000. Send these lines first in the order shown.

```text
QUEUE work 96 3 1
QUEUE alerts 64 2 2
QUEUE archive 96 2 0
FILTER urgent priority >= 6 OR body PREFIX red
FILTER recent age < 6 AND NOT key = k0
BIND work orders.# ALL
BIND alerts orders.*.* urgent
BIND archive orders.# recent
QUOTA east 6 2
RULE west DENY orders.r0.#
```

Set r to 97. For i from 0 through N-1, update r to `r * 48271 % 2147483647`
once. All divisions below are integer floor division. In order:

1. If i modulo 4 is 0 send `TICK 1`.
2. Let producer be east if r is even, west otherwise. Color is red when
   r modulo 7 is 0, blue otherwise. Let P be
   `PUB {producer} {i+1} orders.r{r/2%6}.s{r/12%4} k{r/48%8} {r/384%10} {r/3840%4} {8+r/15360%20} {1 if i%5==0 else 0} {color}{r%10000}`.
   Send P. When i modulo 19 is 0 send P a second time.
3. If i modulo 2 is 0 send `FETCH work alice 2 3`. If i modulo 3 is
   0 send `FETCH alerts bob 2 4`. If i modulo 4 is 0 send
   `FETCH archive eve 3 2`. Process each reply immediately, in list
   order, before the next fetch. For each delivery with receipt t,
   if t modulo 11 is 0 do nothing. Otherwise if t modulo 7 is 0 send
   NACK. Otherwise send ACK. Use the fetch queue, worker and receipt.
4. If i modulo 31 is 0 send `REPLAY work`. If i modulo 47 is 0 send
   `REPORT alerts ALL`. If i modulo 59 is 0 send
   `GROUP archive ALL key`.

Finally send these lines in order.

```text
TICK 3
DISCONNECT alice
INFO work
INFO alerts
INFO archive
AUDIT
STATS
```

Count every request and every FETCH delivery. Compute a checksum over all
reply bytes including every terminating LF, starting with zero and setting
`h = (h * 131 + byte) % 1000000007` per byte. Print
`message_broker events={N} requests={count} accepted={accepted} deliveries={delivered} acked={acked} checksum={h}`.
Accepted and acked are from STATS. The client checks that the delivery
count agrees with STATS. Expected policy errors still enter the checksum.

# The ten programs

Every program takes one size, makes its own input from the generator
`state = state * 48271 % 2147483647` (its seed is in the source), and prints one
line, `<name> key=value ...`. Aura and Rust use the same steps and the same
shape of data. Both are single threaded and use only the standard library.
Arithmetic is on 64-bit integers and floats unless stated.

1. **semantic_response_cache** `<requests>`. A model server's cache of answers,
   found by meaning. A request has a tenant, a topic and a 32-value 32-bit unit
   vector near its topic's centre. An entry has its vector, tenant, answer
   text, expiry time and time of last use. For each request, scan the tenant's
   entries, drop expired ones, and return the most similar one if its dot
   product is over a threshold. On a miss, make an answer and store it; when
   the tenant is over its limit, evict the least recently used entry. Report
   hits, misses, expired, evicted, answer bytes and the summed similarity to 3
   decimals.
2. **pipeline_stage_partition** `<models>`. Each model is a list of 48 layers with
   a name, compute cost, parameter bytes and activation bytes. Split the list
   into 8 consecutive stages that minimise the slowest stage (compute plus the
   transfer of the activations it receives), with a memory limit for each
   stage, by dynamic programming over a table. Walk the choices back into stage
   objects. If no split fits, raise the limit by a quarter and try again.
   Report summed slowest-stage cost, retries, a checksum of the cuts, and
   transferred bytes.
3. **knowledge_graph_rules** `<people>`. An agent's memory of facts: subject,
   relation, object, all text. Index facts by relation and subject and by
   relation and object, in dictionaries. Apply rules with two joined conditions
   (such as "works_at(x, y) and located_in(y, z) gives based_in(x, z)") from a
   queue of new facts until nothing new appears. Then answer queries of two
   patterns. Report given facts, derived facts for each rule, queue steps, and
   answers with a checksum.
4. **einsum_contraction_order** `<networks>`. Read an expression such as
   `ab,bcd,de->ae` of 8 tensors with up to 12 indices. Find the cheapest order
   of pairwise contractions by dynamic programming over subsets of tensors,
   where a contraction costs the product of the sizes of all its indices. Print
   the order as nested brackets. Then contract each network's tensors (index
   sizes 2 to 4) in that order with plain loops on flat lists of floats.
   Report summed cost, bracket text length, and the summed result to 3 decimals.
5. **stratified_group_split** `<rows>`. Rows have an identifier, a group (a
   patient, by text name) and one of 6 labels. Split into 5 folds so that no
   group is in two folds and label proportions stay even: count labels for each
   group, order groups by how uneven their counts are and then by name, and
   put each in the fold that keeps the spread of label shares lowest. Then list
   each fold's rows and check that groups do not cross. Report rows in each
   fold, the largest difference in label share to 5 decimals, and a checksum.
6. **recurring_calendar** `<rules>`. Repeating events: daily, weekly on given
   weekdays, monthly on a day or on the n-th weekday, and yearly, with an
   interval, an end by count or date, and excluded dates. Read each rule from
   text such as `FREQ=WEEKLY;INTERVAL=2;BYDAY=MO,WE;COUNT=20`, expand it within
   two years, using own date arithmetic, sort all events by day and start
   minute, and find overlaps for each room. Report events, excluded, overlaps,
   the busiest day and a checksum.
7. **type_unification** `<programs>`. Infer types for generated expressions of a
   small functional language: numbers, booleans, variables, functions, calls,
   `let` with generalisation, `if` and pairs. Types are variables, constants,
   functions and pairs. Use a substitution, an occurs check, and an environment
   of named schemes. Print each result type as text, with `t0`, `t1` for variables.
   Report well-typed programs, mismatches, infinite types, unifications, and a
   checksum of the texts.
8. **stream_reassembly** `<packets>`. Packets of 64 connections arrive out of
   order, repeated and overlapping. A connection is found by its address pair
   in a dictionary. Keep segments that arrive early in an ordered list, trim
   overlaps, and append bytes in order to the connection's output, split into
   length-prefixed messages. A connection closes when its end marker is
   reached and may open again. Report messages, message bytes, duplicate bytes,
   early segments, the most bytes held, and a checksum.
9. **base32_with_checksum** `<records>`. Encode random payloads of 10 to 40 bytes
   as Bech32-style text: a prefix, 5-bit groups through an alphabet, and a
   6-character polymod checksum. Damage one text in 4 by changing a character,
   then decode all: check case and characters, verify the checksum, and convert
   back to bytes. Report decoded, each kind of rejection, text length, and a
   checksum of the decoded bytes.
10. **bank_queue_events** `<customers>`. A branch with 6 tellers of different
    speeds, and three kinds of customer with a queue each. An event heap ordered
    by time and then number holds arrivals, finished services, teller breaks and
    customers who give up. A free teller takes from the priority queue first,
    then the longest waiting. Report served, gave up, mean and longest wait by
    kind to 3 decimals, and each teller's busy share.

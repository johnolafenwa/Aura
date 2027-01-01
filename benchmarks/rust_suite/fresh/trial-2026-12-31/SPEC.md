# Trial programs

Every program takes one size, makes its own input from the generator
`state = state * 48271 % 2147483647` (its seed is in the source), and prints one
line, `<name> key=value ...`. Aura and Rust use the same steps and the same
shape of data. Both are single threaded and use only the standard library.
Arithmetic is on 64-bit integers and floats unless stated.

1. **plan_graph_executor** `<plans>`. An agent's plan is 40 named steps, each
   with a tool name, a duration, and up to 3 earlier steps it needs, by name.
   For each plan: resolve names through a dictionary, compute each step's
   longest remaining path, then simulate 4 workers with a ready heap (longest
   path first, then lowest number) and a running heap (earliest finish first).
   One attempt in 8 fails. A step is retried twice, after a wait that doubles.
   When it fails for good, every step that needs it is skipped. Report
   finished, failed, skipped, retries, and total elapsed time.
2. **filtered_cosine_top_k** `<documents>`. Documents have an id, a language, a
   year and a 64-value 32-bit vector. For each of 50 queries, scan the
   documents that match a language and a minimum year, and keep the 10 most
   similar by cosine in a small heap. Report a checksum of ids and the summed
   scores to 3 decimals.
3. **masked_softmax_attention** `<sequence length>`. Self-attention with 4 heads
   of 16, over 64-wide 32-bit activations: project to queries, keys and values,
   score, mask later positions and padding, softmax, mix, project. Plain loops
   over flat lists, two layers. Report the sum and the largest output to 3
   decimals.
4. **gradient_boosted_stumps** `<rows>`. 8 feature columns and a noisy target.
   Sort each column's row order once. For 20 rounds, find the split with the
   most squared-error gain over all features, and update the predictions by a
   learning rate of 0.3. Report the first and last mean squared error and how
   many different features were used.
5. **shard_placement_planner** `<layers>`. Make a model's tensor records (dotted
   name, number type, shape). Group them by layer by reading the name, size each
   group, order groups by size then name, and put each on the device with the
   most room of 8, or on disk. Report bytes for each kind of place, the number
   of moves between devices in layer order, and the length of a text manifest.
6. **payroll_run** `<employees>`. An employee is paid a salary, by the hour with
   overtime over 40 hours a week, or a base plus commission on a list of sales.
   Take pension and tiered tax in whole cents, write a payslip line, and total
   by department. Report totals, the highest paid department, and text length.
7. **spelling_corrector** `<queries>`. A vocabulary of 20,000 made-up words with
   counts. For each query, a vocabulary word with one random edit, look up the
   word, then every string one delete, swap, replacement or insertion away, and
   take the commonest. Report how many were corrected and how many match the
   original.
8. **quadtree_neighbours** `<points>`. Insert points into a quadtree whose leaves
   hold 8, then for every fourth point count the points within a radius and find
   the nearest other point. Report nodes, the total count, and the summed
   nearest distance to 3 decimals.
9. **pratt_parser_and_folding** `<expressions>`. Generate infix expressions as
   text over numbers, three variables, `+ - * /`, unary minus and brackets. Read
   tokens, parse by binding power into a tree, fold constants and simplify
   `x*1`, `x*0`, `x+0`, print the tree back to text, and evaluate it. Report
   nodes before and after, text length, and a checksum of values.
10. **http_request_head_parser** `<rounds>`. Build one buffer of 500 pipelined
    requests with 4 to 11 headers and some bodies. Each round parses all of it
    from bytes: method, percent-decoded path, query pairs, version, headers with
    case-insensitive lookup, body skipped by `Content-Length`, and keep-alive.
    Report requests, headers, query pairs, body bytes, closes and a checksum.

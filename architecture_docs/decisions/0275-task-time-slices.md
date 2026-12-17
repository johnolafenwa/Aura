# 0275. Task Time Slices

Accepted.

Use a 5 ms elapsed slice checked at compiler scheduling points.
Each dispatch starts a new slice. A task can yield earlier for local work.
An expired slice returns control to the scheduler even without local peers.
The scheduler gives ready peers a turn. Neither backend promises an
execution order or a maximum delay between checks.

Separate logical worker assignment from stack ownership. Keep the stack
on its carrier so cached thread-local addresses remain valid. Scheduling
does not transfer ownership of a held Shared lock or inspect cancellation.

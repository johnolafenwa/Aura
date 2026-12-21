# 0277. Process Start Scheduling

Run process creation and pipe setup as one owned blocking job when another
task can run. Preserve the single-task fast path. Do not cancel the wait
for an accepted launch. The caller needs the child handle to supervise or
close the process. Propagate launch errors through the existing process API.

Reserve a pending restart under the supervisor lock, release the lock
before submission, and check the reservation before publishing the child.
If a stop removed the reservation, close the child outside the lock.

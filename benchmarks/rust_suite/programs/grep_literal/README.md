# grep_literal

Searches a service log for eight literal words and adds up the matching lines
and their numbers.

- **Aura** and **ordinary Rust** go through the lines and test each one.
- **Expert Rust** is ripgrep's own search crates. They look for the word in
  the whole buffer and only then find the line.

The log is one block of 4,000 lines, repeated, so making it takes little time.
Aura limits a string to 64 MiB, which sets the largest size.

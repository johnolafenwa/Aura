# grep_tree

Writes a tree of small files, then searches it for six words, five times over.
Directories named in the tree's `.ignore` file are skipped.

- **Aura** lists the files, then starts 16 tasks that each search a part.
- **Ordinary Rust** does the same with one thread per CPU.
- **Expert Rust** is ripgrep's parallel walk and searcher.

Aura and ordinary Rust read only plain directory names from `.ignore`, and
only at the top of the tree. The tree has nothing else in it.

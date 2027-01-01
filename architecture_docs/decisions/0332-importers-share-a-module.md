# ADR-0332: Importers share a module

Status: Accepted.

## Context

`import m` gives a module a namespace that holds the declarations of `m` and, under
`imported_modules`, the namespaces that `m` imports. Each import copied that whole
tree. A module that two others import was copied twice, and everything below it with
it. The size of the tree followed the number of import paths, which can double with
each layer of modules. Applications of 5,500 to 7,200 lines took 20 to 55 s to check
and up to 3 GB. Sixteen small modules that each import the five before them used
13.6 GB, and the system stopped the compiler.

## Decision

- `SharedNamespace` is a counted reference to a `ModuleNamespace`. Imports, the module
  registry and the namespaces themselves hold shared namespaces. A change through
  `DerefMut` copies the one namespace that changes. Its children stay shared.
- The module loader builds the namespace of a module once for each path that names it,
  and gives the same one to every importer and to the registry. It also shares the
  checked program instead of copying it for each import.
- The loader builds the builtin part of the registry again only when the program
  imports another builtin module with Aura source, or the build configuration changes.
- `reachable_namespaces` visits each namespace once: a namespace, its nested modules,
  then its imports. All searches through imports use it. The order is that of the
  first visit in a walk along every path, so a search finds the same declaration as
  before.
- What the checker recorded for a module, such as narrowed reads, is looked up in the
  registry under the path of the module. Only a module that the registry does not hold
  is searched for.
- A function that the native backend compiles declares the functions it calls at their
  first use. It declared every function of the program before, so that part of a build
  grew with the square of the number of functions.

## Rules for new code

- Do not write a recursive walk over `imported_modules`. Use `reachable_namespaces` or
  `reachable_from`.
- A walk over `modules` alone may recurse. Nested modules are the segments of dotted
  imports, and form a tree.

## Consequences

- The number of namespaces is at most the number of modules. In a dependency package it
  is at most the number of import statements, because the package's prefix is added for
  each importing module.
- Output does not change. Diagnostics and built files are the same as before.
- A module still registers the types of all modules below it, so that part of checking
  grows with the number of modules times the depth of the program.
- `shared_imports_tests.rs` checks 60 modules with about 10^15 import paths between the
  last and the first, and counts the namespaces.

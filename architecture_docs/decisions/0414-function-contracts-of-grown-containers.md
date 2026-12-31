# ADR-0414: A container's functions keep their contract when it grows

Status: Accepted.

## Context

MIR validation records the contract of each function a container holds. It
names elements of a literal by position, and gives all elements one name once
a call such as `append` changes the container. Where two paths met, a name
present on one path only was refused. A list written with its first elements
and then grown in a loop met itself with both kinds of name, so `aura build`
and `aura run` stopped with AU2999 on a valid program.

## Decision

Where two paths, or a container and an added element, name different elements
of one container, validation gives the elements of both one name and merges
their contracts. The positions of a tuple are the same on every path, so they
keep their own names.

The rule that contracts must be identical does not change. Functions with
different contracts in one container are still refused.

Completion: the `function_lists_grow_from_literals` and
`function_lists_of_different_lengths` run-pass fixtures.

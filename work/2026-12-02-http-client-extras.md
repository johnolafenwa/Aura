# HTTP Client Extras

Add proxy selection, cookie storage, ordered headers, and streamed
uploads to `http.Client`. The design is in [checkpoint 54](../architecture_docs/54-http-client-extras-design-checkpoint.md).

The HTTP runtime keeps its existing ten-argument native entry. The
compiler gives that entry a body union and a settings tuple. New runtime
modules cover proxy routing, cookie matching, and upload framing. The
standard library provides the typed client methods and cookie jar.

The tests use loopback servers. They cover the proxy request forms,
ordered cookies across redirects, and a producer that waits until the
server receives its first chunk. The Aura example is exercised through
the interpreter and a native build.

The first CLI test run against the original compiler reports `AU2999`
because `Client` lacks `trust_env`. The initial three Rust loopback
regressions pass after the runtime change. The dependency audit and the
eight binary-size script tests pass. `psl` and `psl-types` declare MIT
or Apache-2.0 licenses. The runtime also uses `time`, which is already
in the workspace lockfile.

The focused HTTP runtime suite passes all 54 tests. It covers direct
routing, HTTPS tunnels over cleartext and TLS proxies, `NO_PROXY`, cookie
scope and expiry, and streamed redirects. Rust Clippy passes for all
runtime targets with warnings treated as errors. The documentation
checker passes all 1,230 examples.

Both `aura run` and a direct native build of the upload example print the
expected three lines for the generator and file inputs. The runtime
accepts the native backend's bare sync handle and the interpreter's
mutex wrapper through the same HTTP entry.

# Publish Data Format Imports

`codex/data-formats-imports` publishes the codecs from ADR-0185 through
ADR-0187 after the HTTP and benchmark follow-up pull requests merged.

The example checks initially failed because Aura could not resolve `yaml`
or `xml` and `toml` had no `parse` member. The follow-up adds one native
host entry block per format and uses the same runtime adapters in the
interpreter. The XML reader keeps its parser and file in a managed handle.

The comparison release before this branch measured 1,211,072 bytes for
Linux hello world. The example test exercises the public imports through
both execution modes.

Enabling the staged codecs in the runtime's fat LTO unit initially added
4,744 bytes to that executable. The parser entry points now live in
`aura-format-codecs` so the native linker can discard their objects and
constant pools when there are no calls to the formats.

The Linux release comparison measured 1,211,072 bytes on both revisions.
The symbol and string checks found no format codec symbols or parser paths
in hello world.

The standalone runtime uses isolated parser objects. The compiler enables
`interpreter-lto` for its Rust executable. A release link test exercises all
three codecs with that feature.

The same macOS runner image reproduced a 48-byte increase on the first
import build. The codec crate now holds the XML type names, the TOML host
constants, and the XML writer's typed collection allocations. XML lookups
reuse canonical optional unions and read the existing path storage.

The macOS linker also drops unused dynamic library load commands for release
programs that have no foreign calls, assembly, or native linker settings.
The strip step keeps undefined and dynamically referenced symbols for those
programs. Foreign calls retain the existing linker and strip policy.

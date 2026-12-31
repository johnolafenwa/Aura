# A Proved Decompressor

[`examples/packages/inflate`](https://github.com/johnolafenwa/Aura/tree/main/examples/packages/inflate)
unpacks gzip and zip files. It is written in Aura, and `aura verify --strict`
proves that no input can crash it or make it read outside its data.

A decompressor is a hard case for this. Every byte it reads comes from
outside, and the format is full of lengths and distances that say where to
read and write next. A wrong bound there is a well-known source of security
bugs in decoders written in C.

## What Is Proved

For any bytes, any length and any limit you pass:

- It never reads or writes outside a list.
- No integer overflows, no shift is out of range and nothing divides by zero.
- Every loop ends.
- It never returns more bytes than the caller's limit.

All 885 checks are proved in 63 functions. The package contains no
`@trusted` mark, so no part of it is taken on faith. Prove it yourself:

```bash
aura verify --strict examples/packages/inflate
```

## What Is Not Proved

**The proof covers safety, not correct output.** It says that the decoder
cannot crash on a file. It does not say that the bytes it returns are the
ones that were compressed. A decoder that always returned an empty list
would pass the same proof.

Output is checked by testing instead:

| Compared with | Input | Result |
| --- | --- | --- |
| zlib's own test streams | 19 hand-made DEFLATE streams from `infcover.c`, each at one rule or limit of the format | all agree |
| The library's [`gzip`](/manual/gzip) module | 300,000 seeded files, most of them damaged; about 68,000 were still whole | both decoders return the same bytes or both refuse, every time |
| The original files | 11 public files, each compressed 14 ways | all 154 come back unchanged |

gzip and zip also store a checksum of the original bytes. The program
compares it at run time and refuses a file that does not match.

The proof has its own limits too. It relies on the verifier, the solver, the
compiler and Aura's runtime being right. It does not cover running out of
memory: choose a limit your machine can hold. Reading and writing files is
the job of the [`fs`](/manual/filesystem) module.

## Speed

`aura build` leaves out the checks it proves. In the program below that is 570
checks, and the same program built with `--keep-proved-checks` runs 3.6 times
the instructions and takes 1.9 times as long. The benchmark `gunzip` decompresses the same generated files
with three decoders:

| Decoder | Time | Instructions |
| --- | ---: | ---: |
| `zlib-rs`, called from Rust | 209 ms | 1,801.5M |
| This decoder, in Aura | 259 ms | 1,577.3M |
| zlib, called from Python | 311 ms | not counted |

These are medians of ten whole-process runs on 30 December 2026, in a Linux
x86-64 container with 4 vCPUs. `zlib-rs` is the decoder inside Aura's own
`gzip` module.

On single files the result depends on the data. This is the decoder alone,
against zlib 1.3 in C, on files from the public test set of Google's Snappy:

| File | Aura, microseconds | zlib, microseconds |
| --- | ---: | ---: |
| `alice29.txt` | 596 | 661 |
| `lcet10.txt` | 1,715 | 1,725 |
| `plrabn12.txt` | 2,148 | 2,224 |
| `kppkn.gtb` | 459 | 567 |
| `urls.10K` | 2,916 | 2,662 |
| `html` | 223 | 179 |
| `geo.protodata` | 212 | 168 |
| `paper-100k.pdf` | 673 | 455 |
| `fireworks.jpeg` | 283 | 196 |

It keeps up on text and is up to 1.5 times slower on data that is already
compressed.

## Use It

The package is a program and a library. As a program:

```bash
aura build -o inflate examples/packages/inflate/src/main.au
./inflate notes.txt.gz notes.txt
./inflate photos.zip
./inflate photos.zip cat.jpg cat.jpg
```

The second command lists a zip file, and the third unpacks one entry of it.

From another package, add it as a [path dependency](/manual/packages) and
call `gunzip` with the bytes and the most you will accept back:

```aura fragment
import inflate.gunzip

match gunzip.gunzip(packed, 10_000_000):
    case Result.Ok(plain):
        print(len(plain))
    case Result.Err(error):
        print(error)
```

`inflate.unzip` lists and unpacks zip entries, and `inflate.deflate` decodes a
bare DEFLATE stream. A zip file that is encrypted, split into parts or in the
zip64 format is refused with an error.

## How The Proof Stays Small

Three choices do most of the work:

- **One reading position.** The decoder keeps a single bit offset into the
  input. The fast loop runs only while eight more bytes can be read, so its
  condition is what proves each read is in range.
- **Masks instead of promises.** A number taken from a table is masked where
  it is used, as in `primary[word & 1023]` for a table of 1,024. The verifier reads the range off
  the code, so no proof depends on what a table holds.
- **Room before writing.** The output list grows first, with space for the
  longest match. The writes after that are in range by arithmetic.

None of the contracts needs a `forall`, so each check is proved within the
one second a plain `aura build` allows, and the build can leave it out.

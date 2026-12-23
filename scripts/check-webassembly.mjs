// Run with the same compiler for host and WebAssembly builds.
import assert from 'node:assert/strict'
import { execFileSync, spawnSync } from 'node:child_process'
import { copyFileSync, existsSync, mkdtempSync, readFileSync, rmSync, statSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join, resolve } from 'node:path'

const aura = resolve(process.argv[2] ?? join('target', 'debug', 'aura'))
const fixtures = join('crates', 'aura-compiler', 'tests', 'fixtures', 'run-pass')
const examples = join('examples', 'webassembly')
const work = mkdtempSync(join(tmpdir(), 'aura-wasm-'))

function run(program, ...args) {
  return execFileSync(program, args, {
    stdio: ['ignore', 'pipe', 'inherit'],
    encoding: 'utf8',
    timeout: 300_000,
  }).replaceAll('\r\n', '\n')
}

function build(source, name, ...flags) {
  const output = join(work, name)
  run(aura, 'build', ...flags, '-o', output, source)
  console.log(`${name} (${statSync(output).size} bytes)`)
  return output
}

function compare(source, name, expected) {
  const wasm = build(source, name + '.wasm', '--target', 'wasm32-wasip1')
  const checked = build(source, name + '-checked.wasm', '--target', 'wasm32-wasip1',
    '--keep-proved-checks')
  const native = build(source, process.platform === 'win32' ? name + '.exe' : name)
  const output = run(native)
  assert.equal(output, expected, source)
  assert.equal(run('wasmtime', 'run', wasm), output, source)
  assert.equal(run('wasmtime', 'run', checked), output, source)
}

function checkWasiHost() {
  // With no -o, the command should be written beside the source.
  const source = join(work, 'host.au')
  copyFileSync(join('crates', 'aura', 'tests', 'fixtures', 'wasm_host.au'), source)
  run(aura, 'build', '--target', 'wasm32-wasip1', source)
  const wasm = join(work, 'host.wasm')
  const directory = mkdtempSync(join(work, 'files-'))
  writeFileSync(join(directory, 'marker'), '')
  assert.equal(run('wasmtime', 'run', wasm), 'false\nunset\ntrue\ntrue\n')
  const granted = run('wasmtime', 'run', '--dir', directory + '::.',
    '--env', 'AURA_WASI_TEST=visible', wasm)
  assert.equal(granted, 'true\nvisible\n42\ntrue\ntrue\n')
}

function expectDiagnostic(source, code, ...flags) {
  const output = join(work, 'rejected.wasm')
  const result = spawnSync(aura, ['build', ...flags, '-o', output, source], {
    encoding: 'utf8',
    timeout: 120_000,
  })
  assert.ifError(result.error)
  assert.ok(result.status > 0, `expected ${code} for ${flags.join(' ')} ${source}`)
  assert.ok(result.stderr.includes(code), result.stderr)
  assert.ok(!existsSync(output))
}

async function checkExports() {
  const library = build(join(examples, 'exports.au'), 'exports.wasm',
    '--target', 'wasm32-unknown-unknown', '--lib')
  const { instance, module } = await WebAssembly.instantiate(readFileSync(library))
  assert.deepEqual(WebAssembly.Module.imports(module), [])
  const { add, echo, memory, aura_wasm_alloc, aura_wasm_len, aura_wasm_free } = instance.exports
  assert.equal(add(2_147_483_647, 1), 2_147_483_648n)
  assert.equal(add(-12, 4), -8n)
  for (const text of ['Aura', '水🌍', 'a\0b', '']) {
    const bytes = new TextEncoder().encode(text + '\0')
    const input = aura_wasm_alloc(bytes.length) >>> 0
    assert.notEqual(input, 0)
    new Uint8Array(memory.buffer, input, bytes.length).set(bytes)
    const result = echo(input) >>> 0
    assert.notEqual(result, 0)
    // Even when echo reuses the input, the result holds its own reference.
    aura_wasm_free(input)
    assert.equal(aura_wasm_len(result), bytes.length - 1)
    // An allocation or call can grow memory and detach the previous buffer.
    assert.deepEqual(new Uint8Array(memory.buffer, result, bytes.length), bytes)
    aura_wasm_free(result)
  }

  // Check invalid UTF-8 and a missing terminator in fresh instances.
  for (const bytes of [[0xff, 0], [65, 66]]) {
    const { exports } = await WebAssembly.instantiate(module)
    const ptr = exports.aura_wasm_alloc(bytes.length) >>> 0
    assert.notEqual(ptr, 0)
    new Uint8Array(exports.memory.buffer, ptr, bytes.length).set(bytes)
    assert.throws(() => exports.echo(ptr), WebAssembly.RuntimeError)
  }
}

console.time('WebAssembly checks')
try {
  for (const name of [
    'alias_scalar_annotation',
    'default_integer_above_int32_succeeds',
    'for_range',
    'list_len_range',
    'boolean_logic',
    'borrow_str',
    'string_concat',
    'refinements_signature',
  ]) {
    const expected = readFileSync(join(fixtures, name + '.stdout'), 'utf8')
    compare(join(fixtures, name + '.au'), name, expected.replaceAll('\r\n', '\n'))
  }
  compare(join(examples, 'hello.au'), 'hello', 'Hello, WebAssembly!\n')
  checkWasiHost()
  await checkExports()
  for (const name of ['process_empty_command', 'closure_task_target']) {
    expectDiagnostic(join(fixtures, name + '.au'), 'AU3100', '--target', 'wasm32-wasip1')
  }
  expectDiagnostic(join(examples, 'exports.au'), 'AU3101',
    '--target', 'wasm32-wasip1', '--lib')
  expectDiagnostic(join(examples, 'hello.au'), 'AU3101',
    '--target', 'wasm32-unknown-unknown')
} finally {
  rmSync(work, { recursive: true, force: true })
  console.timeEnd('WebAssembly checks')
}

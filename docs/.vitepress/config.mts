import { defineConfig } from 'vitepress'
import { AURA_LANGUAGE, AURA_LANGUAGE_LABEL } from './aura-language.mjs'
import { AURA_RELEASE, resolveImplementationCommit } from './release-metadata.mjs'
import { bookSidebar } from './book-sidebar.mjs'
import { fileURLToPath } from 'node:url'

const base = process.env.VITEPRESS_BASE ?? '/'
const implementationCommit = resolveImplementationCommit()
const proposalStem = 'auro' + 'ra_language_proposal.md'
const bookDirectory = fileURLToPath(new URL('../book', import.meta.url))

export default defineConfig({
  title: 'Aura',
  description: 'Aura is a compiled, statically typed programming language with Python-inspired syntax, deterministic ownership, structured concurrency, and native executables for reliable software.',
  lang: 'en-US',
  base,
  vite: {
    define: {
      __AURA_RELEASE_VERSION__: JSON.stringify(AURA_RELEASE.version),
      __AURA_RELEASE_CHANNEL__: JSON.stringify(AURA_RELEASE.channel),
      __AURA_IMPLEMENTATION_COMMIT__: JSON.stringify(implementationCommit)
    }
  },
  head: [['link', { rel: 'icon', type: 'image/svg+xml', href: `${base}aura-mark.svg` }]],
  cleanUrls: true,
  srcExclude: [proposalStem, 'ml_systems_support_plan.md', 'testing_strategy.md', 'book/STYLE.md', 'book/OUTLINE.md'],
  lastUpdated: true,
  markdown: {
    lineNumbers: true,
    languages: [AURA_LANGUAGE],
    languageAlias: {
      ebnf: 'txt'
    },
    languageLabel: {
      aura: AURA_LANGUAGE_LABEL
    },
    shikiSetup(highlighter) {
      if (!highlighter.getLoadedLanguages().includes('aura')) {
        throw new Error('the source.aura syntax grammar did not load')
      }
    }
  },
  themeConfig: {
    logo: '/aura-mark.svg',
    siteTitle: 'Aura',
    search: {
      provider: 'local'
    },
    nav: [
      { text: 'Install', link: '/install/' },
      { text: 'Book', link: '/book/' },
      { text: 'Manual', link: '/manual/' },
      { text: 'Verification', link: '/manual/verification' },
      { text: 'Downloads', link: '/downloads' },
      { text: 'Why Aura', link: '/positioning' },
      { text: 'Examples', link: 'https://github.com/johnolafenwa/Aura/tree/main/examples' },
      { text: 'GitHub', link: 'https://github.com/johnolafenwa/Aura' }
    ],
    sidebar: {
      '/book/': bookSidebar(bookDirectory),
      '/install/': [
        {
          text: 'Install Aura',
          items: [
            { text: 'Choose A Platform', link: '/install/' },
            { text: 'macOS', link: '/install/macos' },
            { text: 'Linux', link: '/install/linux' },
            { text: 'Windows', link: '/install/windows' },
            { text: 'Windows With WSL', link: '/install/windows-wsl' },
            { text: 'Package Managers', link: '/install/package-managers' },
            { text: 'VS Code Extension', link: '/install/vscode' },
            { text: 'Release Downloads', link: '/downloads' }
          ]
        }
      ],
      '/manual/': [
        {
          text: 'Manual',
          items: [
            { text: 'Overview', link: '/manual/' },
            { text: 'Language Specification', link: '/manual/language-specification' },
            { text: 'Status And Compatibility', link: '/manual/status-and-compatibility' },
            { text: 'Lexical Structure', link: '/manual/lexical-structure' },
            { text: 'Complete Grammar', link: '/manual/grammar' },
            { text: 'Compile-Time Evaluation', link: '/manual/compile-time' },
            { text: 'Names And Scopes', link: '/manual/names-and-scopes' },
            { text: 'Types', link: '/manual/types' },
            { text: 'Static Semantics', link: '/manual/static-semantics' },
            { text: 'Expressions', link: '/manual/expressions' },
            { text: 'Statements', link: '/manual/statements' },
            { text: 'Tuples', link: '/manual/tuples' },
            { text: 'Assertions', link: '/manual/assertions' },
            { text: 'Contracts', link: '/manual/contracts' },
            { text: 'Verification', link: '/manual/verification' },
            { text: 'What Proofs Trust', link: '/manual/trust' },
            { text: 'A Proved Decompressor', link: '/manual/proved-decompressor' },
            { text: 'A Proved Tokenizer', link: '/manual/proved-tokenizer' },
            { text: 'An Inference Server', link: '/manual/inference-server' },
            { text: 'Spec Mutation Testing', link: '/manual/spec-mutation' },
            { text: 'Library Contracts', link: '/manual/library-contracts' },
            { text: 'Functions', link: '/manual/functions' },
            { text: 'Closures', link: '/manual/closures' },
            { text: 'Foreign Function Interface', link: '/manual/ffi' },
            { text: 'C Libraries', link: '/manual/c-libraries' },
            { text: 'WebAssembly', link: '/manual/webassembly' },
            { text: 'Freestanding Builds', link: '/manual/freestanding' },
            { text: 'Memory Module', link: '/manual/mem' },
            { text: 'Classes', link: '/manual/classes' },
            { text: 'Enums And Pattern Matching', link: '/manual/enums-and-match' },
            { text: 'Generics And Traits', link: '/manual/generics-and-traits' },
            { text: 'Ownership And Borrowing', link: '/manual/ownership-and-borrowing' },
            { text: 'Execution Model', link: '/manual/execution-model' },
            { text: 'Collections', link: '/manual/collections' },
            { text: 'Numeric Arrays', link: '/manual/numeric-arrays' },
            { text: 'SIMD Module', link: '/manual/simd' },
            { text: 'Tensor Module', link: '/manual/tensors' },
            { text: 'Numbers Module', link: '/manual/numbers' },
            { text: 'Math Module', link: '/manual/math' },
            { text: 'Bytes, Codecs, And SHA-256', link: '/manual/bytes' },
            { text: 'Crypto Module', link: '/manual/crypto' },
            { text: 'Gzip Module', link: '/manual/gzip' },
            { text: 'Zstandard Module', link: '/manual/zstd' },
            { text: 'Archive Modules', link: '/manual/archives' },
            { text: 'Image Module', link: '/manual/image' },
            { text: 'Regex Module', link: '/manual/regex' },
            { text: 'Time Module', link: '/manual/time' },
            { text: 'Time Zones Module', link: '/manual/tz' },
            { text: 'HTTP Module', link: '/manual/http' },
            { text: 'JSON Module', link: '/manual/json' },
            { text: 'Randomness Module', link: '/manual/randomness' },
            { text: 'Concurrency', link: '/manual/concurrency' },
            { text: 'Sync Module', link: '/manual/sync' },
            { text: 'Recovering From Traps', link: '/manual/failure-recovery' },
            { text: 'I/O Module', link: '/manual/io' },
            { text: 'CSV Module', link: '/manual/csv' },
            { text: 'YAML Module', link: '/manual/yaml' },
            { text: 'XML Module', link: '/manual/xml' },
            { text: 'TOML Module', link: '/manual/toml' },
            { text: 'Filesystem Module', link: '/manual/filesystem' },
            { text: 'Network Module', link: '/manual/network' },
            { text: 'Process Module', link: '/manual/process' },
            { text: 'Control-Plane Modules', link: '/manual/control-plane' },
            { text: 'SQLite Module', link: '/manual/sqlite' },
            { text: 'Packages', link: '/manual/packages' },
            { text: 'Docstrings And API Docs', link: '/manual/docstrings' },
            { text: 'CLI And Tooling', link: '/manual/cli-and-tooling' },
            { text: 'API Index', link: '/manual/api-index' },
            { text: 'Diagnostics', link: '/manual/diagnostics' },
            { text: 'Performance', link: '/manual/performance' },
            { text: 'Current Limits', link: '/manual/current-limits' },
            { text: 'Conformance', link: '/manual/conformance' }
          ]
        }
      ],
      '/': [
        {
          text: 'Aura',
          items: [
            { text: 'Home', link: '/' },
            { text: 'Install', link: '/install/' },
            { text: 'Why Aura', link: '/positioning' },
            { text: 'Downloads', link: '/downloads' },
            { text: 'Release Process', link: '/release-process' },
            { text: 'Book', link: '/book/' },
            { text: 'Manual', link: '/manual/' }
          ]
        }
      ]
    },
    outline: {
      level: [2, 3]
    },
    socialLinks: [
      { icon: 'github', link: 'https://github.com/johnolafenwa/Aura' }
    ],
    footer: {
      message: `Aura ${AURA_RELEASE.version} ${AURA_RELEASE.channel}. Implementation baseline: ${implementationCommit}.`,
      copyright: 'Aura documentation.'
    }
  }
})

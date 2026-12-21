import assert from 'node:assert/strict'
import test from 'node:test'
import { releaseNotes } from './release-notes.mjs'

test('release includes only the tagged version, preserving Markdown and Russian text', () => {
  const source = '## [Unreleased]\r\n- Позже\r\n## [1.2.3]\r\n### Почта\r\n- Окна\r\n## [1.2.2]\r\n- Ранее'
  assert.equal(releaseNotes(source, 'v1.2.3'), '### Почта\n- Окна')
  assert.equal(releaseNotes(source, 'v1.2.2'), '- Ранее')
})

test('invalid tag and missing, duplicate or empty release sections stop publication', () => {
  const heading = '## [1.2.3]\n'
  assert.throws(() => releaseNotes('## [Unreleased]\n- Текст', 'vUnreleased'))
  for (const source of ['## [1.2.30]\n- Текст', heading.repeat(2) + '- Текст', heading + '### Новое\n## [1.2.2]\n- Ранее']) {
    assert.throws(() => releaseNotes(source, 'v1.2.3'))
  }
})

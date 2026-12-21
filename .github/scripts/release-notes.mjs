import { readFileSync } from 'node:fs'
import { pathToFileURL } from 'node:url'

export function releaseNotes(markdown, tag) {
  if (!/^v\d+\.\d+\.\d+$/.test(tag)) throw new Error('Expected tag vX.Y.Z')
  const heading = `## [${tag.slice(1)}]`
  const lines = markdown.replace(/\r\n?/g, '\n').split('\n')
  const matches = lines.flatMap((line, i) => line.trimEnd() === heading ? [i] : [])
  if (matches.length !== 1) throw new Error(`Expected exactly one ${heading} in CHANGELOG.md`)
  const start = matches[0] + 1
  let end = start
  while (end < lines.length && !/^#{1,2}\s/.test(lines[end])) end++
  const notes = lines.slice(start, end).join('\n').trim()
  if (!/^[-*] \S/m.test(notes)) throw new Error(`Missing change list for ${tag}`)
  return notes
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  const source = readFileSync(new URL('../../CHANGELOG.md', import.meta.url), 'utf8')
  process.stdout.write(releaseNotes(source, process.argv[2]))
}

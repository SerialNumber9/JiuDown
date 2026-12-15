import { readFileSync } from 'node:fs'
import { fileURLToPath } from 'node:url'

export const name = 'dsh-plugin-jiudown'
export const inject = ['skills']

const base = new URL('../skills/jiudown/', import.meta.url)
const document = new URL('SKILL.md', base)

export function apply(ctx) {
  const markdown = readFileSync(document, 'utf8').replace(/^\uFEFF/, '').replace(/\r\n/g, '\n')
  const match = /^---\n([\s\S]*?)\n---\n([\s\S]+)$/.exec(markdown)
  if (!match || !/^name: jiudown$/m.test(match[1]) || !match[2].trim()) {
    throw new Error('Missing or invalid JiuDown skill definition')
  }
  // Cordis binds registration and cleanup to the active plugin context.
  ctx.skills.register({
    name: 'jiudown',
    description: 'Read web pages, list downloadable resources and save confirmed selections locally with JiuDown. 网页读取、资源提取与下载。',
    invocation: { userInvocable: true, modelInvocable: true },
    source: 'bundled',
    resourceBase: { kind: 'directory', path: fileURLToPath(base) },
    content: match[2].trim(),
  })
}

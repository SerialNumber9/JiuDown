/** node tools/test_dsh_plugin.mjs <path to @deepseek-ai> [unpacked package] */
import assert from 'node:assert/strict'
import { readFile } from 'node:fs/promises'
import { join, resolve } from 'node:path'
import { pathToFileURL } from 'node:url'
import { spawnSync } from 'node:child_process'

const root = resolve(process.argv[3] || '.')
const load = file => import(pathToFileURL(file))
const pkg = JSON.parse(await readFile(join(root, 'package.json'), 'utf8'))
const patch = await readFile(join(root, pkg.dsh.bundle.patch), 'utf8')
assert.ok(patch.includes('name: ' + pkg.name))
const plugin = await load(join(root, pkg.exports['.']))
assert.equal(plugin.name, pkg.name)
const host = resolve(process.argv[2])
const { Context } = await load(join(host, 'cordis/lib/index.js'))
const { SkillRegistry } = await load(join(host, 'dsh-skill/lib/index.js'))
const ctx = new Context()
const registry = ctx.plugin(SkillRegistry)
try {
  for (let cycle = 0; cycle < 2; ++cycle) {
    const fiber = ctx.plugin(plugin)
    await new Promise(resolve => setImmediate(resolve))
    try {
      assert.deepEqual((await ctx.skills.list()).map(x => x.name), ['jiudown'])
      const skill = await ctx.skills.get('jiudown')
      assert.ok(skill.invocation.modelInvocable && skill.invocation.userInvocable)
      assert.match(skill.content, /^# JiuDown Web Reader/)
      assert.equal(skill.resourceBase.kind, 'directory')
      const cwd = skill.resourceBase.path
      const [exe, ...args] = process.platform === 'win32'
        ? ['powershell.exe', '-NoProfile', '-File', 'scripts/jiudown.ps1']
        : ['bash', 'scripts/jiudown.sh']
      const result = spawnSync(exe, [...args, 'doctor'], {
        cwd, encoding: 'utf8', timeout: 20000,
        env: { ...process.env, JIUDOWN_STATIC: '1', JIUDOWN_SKILL_CLI: '' },
      })
      assert.equal(result.status, 0, result.stderr)
      assert.ok(JSON.parse(result.stdout).data.ok)
    } finally {
      await fiber.dispose()
    }
    assert.deepEqual(await ctx.skills.list(), [])
  }
} finally {
  await registry.dispose()
}
console.log('DSH plugin registration, skill content, doctor and disposal passed twice')

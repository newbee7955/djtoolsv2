// Used by the isolated Rust test. Only the production 1.x readText action
// is invoked. Its sole endpoint is the test runner's local fake S3 bucket.
import { pathToFileURL } from 'node:url'
import { isAbsolute, join } from 'node:path'
import assert from 'node:assert/strict'
const endpoint = process.argv[2]
assert.match(endpoint, /^127\.0\.0\.1:\d{1,5}$/)
const root = process.env.DJ_V1_REFERENCE
assert.ok(root && isAbsolute(root), 'Set DJ_V1_REFERENCE to the optional 1.x checkout')
const source = join(root, 'apps/host/src/main/services/object-operations.ts')
const { performObjectOperation } = await import(pathToFileURL(source).href)
const options = {
  endpoint,
  accessKeyId: 'fixture-access',
  secretAccessKey: 'fixture-secret',
  region: 'us-east-1',
  useSSL: false,
  pathStyle: true
}
const text = 'same content\n'.repeat(32000)
const times = []
for (let i = 0; i < 12; i++) {
  const start = performance.now()
  const response = await performObjectOperation('object-storage', options,
    { op: 'readText', bucket: 'sample', key: 'bench.txt' })
  const ms = performance.now() - start
  assert.equal(response.text.length, text.length)
  assert.ok(response.text === text)
  if (i) times.push(ms)
}
console.log(JSON.stringify(times))
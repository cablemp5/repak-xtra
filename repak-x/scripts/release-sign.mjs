// Signs release checksums with the offline release key, so the app installs only what that key signed (xtra_update.rs).
//   node repak-x/scripts/release-sign.mjs keygen <private key path outside the repo>
//   node repak-x/scripts/release-sign.mjs sign <file>   (reads the key path from RX_RELEASE_KEY, writes <file>.sig)
// A .sig is one line: "<key id> <base64 ECDSA P-256 SHA-256 signature, r and s, 64 bytes>".
import { createHash, createPrivateKey, createPublicKey, generateKeyPairSync, sign } from 'node:crypto'
import { existsSync, readFileSync, writeFileSync } from 'node:fs'
import { resolve } from 'node:path'

const fail = (msg) => { console.error(msg); process.exit(1) }

/** the uncompressed public point (04 || x || y) as hex, and its key id: the first 16 hex digits of its SHA-256 */
function publicHex(key) {
  const { x, y } = createPublicKey(key).export({ format: 'jwk' })
  const hex = '04' + Buffer.from(x, 'base64url').toString('hex') + Buffer.from(y, 'base64url').toString('hex')
  return { hex, id: createHash('sha256').update(Buffer.from(hex, 'hex')).digest('hex').slice(0, 16) }
}

const [cmd, arg] = process.argv.slice(2)
if (cmd === 'keygen') {
  if (!arg) fail('Usage: release-sign.mjs keygen <private key path outside the repo>')
  const out = resolve(arg)
  if (existsSync(out)) fail(`${out} already exists: never overwrite a release key.`)
  if (out.toLowerCase().startsWith(resolve(import.meta.dirname, '..', '..').toLowerCase())) fail('Keep the private key outside the repo.')
  const { privateKey } = generateKeyPairSync('ec', { namedCurve: 'prime256v1' })
  writeFileSync(out, privateKey.export({ format: 'pem', type: 'pkcs8' }), { flag: 'wx' })
  const { hex, id } = publicHex(privateKey)
  console.log(`Private key: ${out}`)
  console.log('Put this line in RELEASE_KEYS (repak-x/src/xtra_update.rs):')
  console.log(`    ("${id}", "${hex}"),`)
} else if (cmd === 'sign') {
  if (!arg) fail('Usage: release-sign.mjs sign <file>')
  const keyPath = process.env.RX_RELEASE_KEY
  if (!keyPath) fail('RX_RELEASE_KEY is not set: point it at the release private key. Nothing was signed.')
  const key = createPrivateKey(readFileSync(keyPath))
  const { id, hex } = publicHex(key)
  // A key the app does not ship would make every copy refuse the release
  const shipped = readFileSync(resolve(import.meta.dirname, '..', 'src', 'xtra_update.rs'), 'utf8').split('const RELEASE_KEYS')[1]?.split('];')[0] ?? ''
  if (!shipped.includes(`("${id}", "${hex}")`)) fail(`The key at RX_RELEASE_KEY (${id}) is not in RELEASE_KEYS (repak-x/src/xtra_update.rs). Nothing was signed.`)
  const sig = sign('sha256', readFileSync(arg), { key, dsaEncoding: 'ieee-p1363' })
  writeFileSync(`${arg}.sig`, `${id} ${sig.toString('base64')}\n`)
  console.log(`Signed: ${arg}.sig`)
} else {
  fail('Usage: release-sign.mjs keygen <path> | sign <file>')
}

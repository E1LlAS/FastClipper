// Private local integration build only. Client secrets stay with the
// loopback process and are never passed to FastClipper or the shell.
import { readFile, mkdir, access } from 'node:fs/promises'
import { dirname, join, resolve } from 'node:path'
import { fileURLToPath, pathToFileURL } from 'node:url'
import { spawn } from 'node:child_process'
import { once } from 'node:events'
import { parseArgs } from 'node:util'
import { listen } from './server.mjs'

const here = dirname(fileURLToPath(import.meta.url))
const read = async file => JSON.parse((await readFile(file, 'utf8')).replace(/^\uFEFF/, ''))
const valid = value => typeof value === 'string' && value.trim() !== '' && !/[\u0000-\u001f]/.test(value)

export function configuration({google, tiktok}, environment, profile) {
  const local = {}
  const app = {...environment, FC_PROFILE_DIR:profile}
  for (const key of Object.keys(app)) {
    if (/^FC_(GOOGLE_|TIKTOK_|SHARE_|TEST)/i.test(key)) delete app[key]
  }
  if (google) {
    const {client_id, client_secret} = google.installed ?? {}
    if (!valid(client_id) || !valid(client_secret)) throw new Error('Google desktop OAuth JSON required')
    local.FC_GOOGLE_CLIENT_ID = app.FC_GOOGLE_CLIENT_ID = client_id.trim()
    local.FC_GOOGLE_CLIENT_SECRET = client_secret.trim()
  }
  if (tiktok) {
    const {client_key, client_secret} = tiktok
    if (!valid(client_key) || !valid(client_secret)) throw new Error('TikTok client key and secret required')
    local.FC_TIKTOK_CLIENT_KEY = app.FC_TIKTOK_CLIENT_KEY = client_key.trim()
    local.FC_TIKTOK_CLIENT_SECRET = client_secret.trim()
  }
  if (!google && !tiktok) throw new Error('No credentials')
  return {local,app}
}

async function start() {
  const {values} = parseArgs({options: {
    google: {type:'string'}, tiktok: {type:'string'}, exe:{type:'string'}, help:{type:'boolean'},
  }})
  if (values.help || (!values.google && !values.tiktok)) {
    console.log('node local.mjs [--google <desktop-client.json>] [--tiktok <tiktok-keys.json>] [--exe <FastClipper-test.exe>]')
    return
  }
  const exe = resolve(values.exe || join(here, 'FastClipper-test.exe'))
  await access(exe)
  const data = process.env.LOCALAPPDATA
  if (!data) throw new Error('Windows profile required')
  const profile = join(data,'FastClipper','PublishTest','Profile')
  const {local,app} = configuration({
    google: values.google && await read(values.google),
    tiktok: values.tiktok && await read(values.tiktok),
  }, process.env, profile)
  await mkdir(profile,{recursive:true})
  const server = await listen(local)
  try {
    const child = spawn(exe, [], {cwd:dirname(exe), env:app, stdio:'ignore', windowsHide:true})
    const [code] = await once(child, 'exit')
    process.exitCode = code ?? 1
  } finally {
    server.close()
  }
}

if (process.argv[1] && pathToFileURL(process.argv[1]).href === import.meta.url) {
  start().catch(error => {
    // Don't print raw JSON, command arguments, keys or code exchange results.
    console.error(error.code === 'EADDRINUSE'
      ? 'Port 36491 is busy. Close the other test session.'
      : 'Check the desktop client files, the private FastClipper build and the Windows profile.')
    process.exitCode = 1
  })
}

// Public desktop apps cannot keep an OAuth client secret. Only this process
// contacts token endpoints. The desktop uploads the video directly to its
// owner platform. Never log request bodies, grant responses, codes or tokens.
const endpoints = {
  youtube: {
    token: 'https://oauth2.googleapis.com/token',
    revoke: 'https://oauth2.googleapis.com/revoke',
    key: 'client_id',
    client: 'FC_GOOGLE_CLIENT_ID',
    secret: 'FC_GOOGLE_CLIENT_SECRET',
    path: '/',
  },
  tiktok: {
    token: 'https://open.tiktokapis.com/v2/oauth/token/',
    revoke: 'https://open.tiktokapis.com/v2/oauth/revoke/',
    key: 'client_key',
    client: 'FC_TIKTOK_CLIENT_KEY',
    secret: 'FC_TIKTOK_CLIENT_SECRET',
    path: '/callback/',
  }
}

function simple(value) {
  return typeof value === 'string' && value.length > 0 && value.length <= 8192 &&
    !/[\u0000-\u001f\u007f]/.test(value)
}
function localCallback(text, path) {
  if (!simple(text)) return false
  try {
    const u = new URL(text)
    return Number(u.port) >= 1024 && Number(u.port) <= 65535 &&
      text === 'http://127.0.0.1:' + u.port + path
  } catch {
    return false
  }
}
function reply(status, data = {}) {
  return Response.json(data, {
    status,
    headers: {
      'Cache-Control': 'no-store',
      'X-Content-Type-Options': 'nosniff',
      'Content-Security-Policy': "default-src 'none'",
    },
  })
}
async function boundedJSON(request) {
  const size = Number(request.headers.get('content-length'))
  if (size > 16384 || !request.body) return null
  const reader = request.body.getReader()
  const decoder = new TextDecoder()
  let text = ''
  let total = 0
  try {
    for (;;) {
      const { done, value } = await reader.read()
      if (done) return JSON.parse(text + decoder.decode())
      total += value.byteLength
      if (total > 16384) {
        await reader.cancel()
        return null
      }
      text += decoder.decode(value, {stream:true})
    }
  } catch {
    return null
  }
}

export async function exchange(request, env, send = fetch) {
  if (request.method !== 'POST' || new URL(request.url).pathname !== '/exchange' ||
      request.headers.has('origin') ||
      request.headers.get('content-type')?.split(';')[0].trim() !== 'application/json') {
    return reply(400)
  }
  const input = await boundedJSON(request)
  if (!input || !['youtube','tiktok'].includes(input.platform)) return reply(400)
  const provider = endpoints[input.platform]
  const client = env[provider.client]
  const secret = env[provider.secret]
  if (!simple(client) || !simple(secret) || client !== input.client_id) return reply(403)
  const body = new URLSearchParams({[provider.key]:client, client_secret:secret})
  const revoke = input.grant_type === 'revoke'
  if (revoke) {
    if (!simple(input.token)) return reply(400)
    if (input.platform === 'youtube') {
      body.delete(provider.key)
      body.delete('client_secret')
    }
    body.set('token',input.token)
  } else if (input.grant_type === 'authorization_code') {
    if (!simple(input.code) || !simple(input.code_verifier) ||
        !/^[A-Za-z0-9._~-]{43,128}$/.test(input.code_verifier) ||
        !localCallback(input.redirect_uri, provider.path)) return reply(400)
    for (const key of ['grant_type','code','redirect_uri','code_verifier']) body.set(key,input[key])
  } else if (input.grant_type === 'refresh_token') {
    if (!simple(input.refresh_token)) return reply(400)
    body.set('grant_type','refresh_token')
    body.set('refresh_token',input.refresh_token)
  } else return reply(400)

  try {
    const response = await send(revoke ? provider.revoke : provider.token, {
      method:'POST', body, redirect:'error', signal:AbortSignal.timeout(18000),
      headers:{'Content-Type':'application/x-www-form-urlencoded', Accept:'application/json'},
    })
    if (!response.ok) return reply(response.status === 429 ? 429 : response.status >= 500 ? 502 : 401)
    const data = await boundedJSON(response)
    if (revoke) return data?.error ? reply(401) : reply(200,{revoked:true})
    if (!data || !simple(data.access_token) || data.error ||
        !(Number.isSafeInteger(data.expires_in) && data.expires_in>0)) return reply(401)
    if ((input.platform==='tiktok' || input.grant_type==='authorization_code') && !simple(data.refresh_token)) return reply(401)
    return reply(200,{
      access_token:data.access_token,
      expires_in:data.expires_in,
      ...(simple(data.refresh_token)?{refresh_token:data.refresh_token}:{}),
    })
  } catch {
    return reply(502)
  }
}

export default { fetch: (request, env) => exchange(request, env) }

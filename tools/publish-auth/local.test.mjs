import test from 'node:test'
import assert from 'node:assert/strict'
import { configuration } from './local.mjs'
import { listen } from './server.mjs'

test('only explicitly configured public identifiers reach the private app process', () => {
  const values = {
    google:{installed:{client_id:'google-id', client_secret:'google-secret'}},
    tiktok:{client_key:'tiktok-id',client_secret:'tiktok-secret'}
  }
  const inherited = {FC_TEST:'old',FC_SHARE_PORT:'6', FC_GOOGLE_CLIENT_SECRET:'hidden', fc_tiktok_client_secret:'hidden'}
  const {local,app} = configuration(values, inherited, 'profile')
  assert.deepEqual(app, {FC_PROFILE_DIR:'profile', FC_GOOGLE_CLIENT_ID:'google-id', FC_TIKTOK_CLIENT_KEY:'tiktok-id'})
  assert.equal(local.FC_GOOGLE_CLIENT_SECRET,'google-secret')
  assert.equal(local.FC_TIKTOK_CLIENT_SECRET,'tiktok-secret')
  assert.throws(() => configuration({google:{web:values.google.installed}}, {}, 'profile'))
  assert.throws(() => configuration({tiktok:{}}, {}, 'profile'))
  assert.throws(() => configuration({}, {}, 'profile'))
  assert.equal(configuration({tiktok:values.tiktok},app,'other').app.FC_GOOGLE_CLIENT_ID,undefined)
})

test('loopback broker rejects browser, wrong-route, and unconfigured requests locally', async () => {
  const port = 38000 + Math.floor(Math.random() * 20000)
  const server = await listen({},port)
  const url = 'http://127.0.0.1:' + port + '/exchange'
  try {
    assert.equal(server.address().address,'127.0.0.1')
    const body = JSON.stringify({platform:'youtube',client_id:'sample',grant_type:'authorization_code'})
    const headers = {'Content-Type':'application/json'}
    assert.equal((await fetch(url)).status,404)
    assert.equal((await fetch(url,{method:'POST',headers:{...headers,Origin:'https://example.test'},body})).status,400)
    const result = await fetch(url,{method:'POST',headers,body})
    assert.equal(result.status,403)
    assert.equal(result.headers.get('cache-control'),'no-store')
    assert.deepEqual(await result.json(),{})
  } finally {
    server.close()
  }
})

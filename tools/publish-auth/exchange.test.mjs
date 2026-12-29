import {test} from 'node:test'
import assert from 'node:assert/strict'
import {exchange} from './exchange.mjs'

const conf={
  FC_TIKTOK_CLIENT_KEY:'tt',FC_TIKTOK_CLIENT_SECRET:'fixture_tt',
  FC_GOOGLE_CLIENT_ID:'yt',FC_GOOGLE_CLIENT_SECRET:'fixture_yt'
}
const auth={platform:'youtube',client_id:'yt',grant_type:'authorization_code',code:'auth',code_verifier:'a'.repeat(43),redirect_uri:'http://127.0.0.1:31000/'}
const request = (data,headers={})=>new Request('https://example.test/exchange',{method:'POST',
  headers:{'content-type':'application/json',...headers},body:JSON.stringify(data)})
const success = {access_token:'access',refresh_token:'refresh',expires_in:3600}
test('only the configured provider receives a PKCE exchange and only grants return',async()=>{
  for (const [platform, client, path, host] of [['youtube','yt','/','oauth2.googleapis.com'],['tiktok','tt','/callback/','open.tiktokapis.com']]){
    const response=await exchange(request({...auth,platform,client_id:client,redirect_uri:'http://127.0.0.1:31000'+path}),conf,async(url,params)=>{
      assert.equal(new URL(url).hostname,host)
      assert.equal(params.body.get('code_verifier'),auth.code_verifier)
      assert.equal(params.body.get('client_secret'),'fixture_'+client)
      assert.equal(params.redirect,'error')
      return Response.json({...success,client_secret:'do_not_return',extra:'do_not_return'})
    })
    assert.equal(response.status,200)
    assert.equal(response.headers.get('cache-control'),'no-store')
    assert.deepEqual(await response.json(),success)
  }
})
test('unrelated, malformed or browser requests never reach OAuth',async()=>{
  let sends=0
  for(const payload of [{platform:'x'},{client_id:'x'},{grant_type:'password'},{code_verifier:'x'},{code:'x'.repeat(20000)},
    {redirect_uri:'http://127.0.0.1.example.org:3333/'},{redirect_uri:'http://127.0.0.1:3333/extra'}]){
    const r=await exchange(request({...auth,...payload}),conf,async()=>{sends++})
    assert.equal(r.ok,false)
  }
  await exchange(request(auth,{origin:'https://example.org'}),conf,async()=>{sends++})
  assert.equal(sends,0)
})
test('rotated credentials are preserved, Google may omit the refresh grant',async()=>{
  for(const platform of ['tiktok','youtube']){
    const client_id=platform==='youtube'?'yt':'tt'
    const result=await exchange(request({platform,client_id,grant_type:'refresh_token',refresh_token:'old'}),conf,
      async(_,options)=>{
        assert.equal(options.body.get('refresh_token'),'old')
        return Response.json(platform==='youtube'?{access_token:'next',expires_in:3600}:success)
      })
    assert.equal(result.status,200)
    assert.equal((await result.json()).refresh_token,platform==='tiktok'?'refresh':undefined)
  }
})
test('only a successful server response confirms revocation',async()=>{
  const data={platform:'tiktok',client_id:'tt',grant_type:'revoke',token:'old'}
  const ok=await exchange(request(data),conf,async(url,options)=>{
    assert.equal(url,'https://open.tiktokapis.com/v2/oauth/revoke/')
    assert.equal(options.body.get('token'),'old')
    return Response.json({})
  })
  assert.equal((await ok.json()).revoked,true)
  const failed=await exchange(request(data),conf,async()=>Response.json({error:'invalid',extra:'private'},{status:403}))
  assert.equal(failed.ok,false)
  assert.deepEqual(await failed.json(),{})
})

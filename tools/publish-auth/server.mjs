// Local integration runner. For distribution put this listener behind an HTTPS
// reverse proxy with request rate limiting, no body logging and no caching.
import {createServer} from 'node:http'
import {Readable} from 'node:stream'
import {pathToFileURL} from 'node:url'
import {exchange} from './exchange.mjs'

export async function listen(credentials, port = 36491) {
if (!Number.isInteger(port) || port < 1024 || port > 65535) throw new Error('Invalid local port')
const server=createServer({maxHeaderSize:8192,requestTimeout:25000,headersTimeout:12000},async(req,res)=>{
  try {
    if (req.method!=='POST' || req.url!=='/exchange') {
      res.writeHead(404).end()
      return
    }
    const request=new Request('http://127.0.0.1:'+port+'/exchange',{
      method:'POST', headers:req.headers, body:Readable.toWeb(req), duplex:'half',
    })
    const response=await exchange(request,credentials)
    res.writeHead(response.status,Object.fromEntries(response.headers))
    res.end(Buffer.from(await response.arrayBuffer()))
  } catch {
    res.writeHead(400).end()
  }
})
  await new Promise((resolve,reject) => {
    server.once('error',reject)
    server.listen(port,'127.0.0.1',resolve)
  })
  return server
}

if (process.argv[1] && pathToFileURL(process.argv[1]).href === import.meta.url) {
  const local=await listen(process.env,Number(process.env.FC_SHARE_PORT ?? 36491))
  console.log('FastClipper exchange ready on loopback port',local.address().port)
}

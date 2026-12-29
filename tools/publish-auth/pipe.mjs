// App-owner test mode. This source is embedded after exchange.mjs in the
// private build. The parent owns both pipes. No key, code or token in argv.
try {
  const buffers = []
  let length = 0
  for await (const chunk of process.stdin) {
    length += chunk.length
    if (length > 32768) throw new Error()
    buffers.push(chunk)
  }
  const {client, secret, body} = JSON.parse(Buffer.concat(buffers).toString('utf8'))
  if (!Object.hasOwn(endpoints, body.platform)) throw new Error()
  const provider = endpoints[body.platform]
  const request = new Request('https://localhost/exchange', {
    method: 'POST', headers: {'Content-Type': 'application/json'}, body: JSON.stringify(body)
  })
  const response = await exchange(request, {[provider.client]: client, [provider.secret]: secret})
  process.stdout.write(JSON.stringify({code:response.status, data:await response.json()}))
} catch {
  process.exitCode = 1
}

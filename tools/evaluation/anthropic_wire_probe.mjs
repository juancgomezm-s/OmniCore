// Capture the installed Pi serializer with fixture credentials and an in-memory transport.
// No agent, user configuration, real credentials, or remote inference is used.
import fs from 'node:fs';
import path from 'node:path';
import {pathToFileURL} from 'node:url';
const [modulePath, outputDirectory] = process.argv.slice(2);
if (!modulePath || !outputDirectory) throw new Error('Expected Pi anthropic module and a fresh output directory.');
fs.mkdirSync(outputDirectory, {recursive: false});
const {stream} = await import(pathToFileURL(path.resolve(modulePath)).href);
const model = {id: 'claude-sonnet-5-5', name: 'Fixture', api: 'anthropic-messages', provider: 'anthropic',
  baseUrl: 'https://fixture.invalid', reasoning: false, input: ['text'],
  cost: {input: 0, output: 0, cacheRead: 0, cacheWrite: 0}, contextWindow: 8192, maxTokens: 2048};
const context = {messages: [
  {role: 'system', content: 'You are OmniCore.', timestamp: 0},
  {role: 'user', content: [{type: 'text', text: 'hola'}], timestamp: 0}
]};
for (const mode of ['api-key', 'oauth']) {
  let captures = 0;
  const events = stream(model, context, {apiKey: mode === 'oauth' ? 'sk-ant-oat01-fixture-only' : 'sk-ant-api-fixture-only',
    maxRetries: 0, maxTokens: 2048, env: {}, cacheRetention: 'none',
    fetch: async (input, init) => {
      const request = input instanceof Request ? input : new Request(input, init);
      if (new URL(request.url).host !== 'fixture.invalid' || ++captures !== 1) throw new Error('Unexpected request.');
      const headers = Object.fromEntries([...request.headers].filter(([name]) =>
        ['accept', 'anthropic-version', 'anthropic-beta', 'anthropic-dangerous-direct-browser-access',
          'x-anthropic-additional-protection', 'x-account-uuid', 'user-agent', 'x-app', 'content-type'].includes(name)));
      const capture = {method: request.method, url: request.url, headers,
        authentication: {bearer: request.headers.get('authorization')?.startsWith('Bearer ') ?? false,
          apiKey: request.headers.has('x-api-key'), fixtureOnly: true}, body: JSON.parse(await request.text())};
      fs.writeFileSync(path.join(outputDirectory, `pi-${mode}.json`), JSON.stringify(capture, null, 2) + '\n', {flag: 'wx'});
      return new Response(JSON.stringify({type: 'error', error: {type: 'rate_limit_error', message: 'Error'}, request_id: 'req_fixture'}),
        {status: 429, headers: {'content-type': 'application/json', 'request-id': 'req_fixture'}});
    }});
  await events.result();
  if (captures !== 1) throw new Error(`Serializer did not reach the fixture transport: ${mode}`);
}
console.log('Captured Pi API-key and OAuth requests; 2 fixture fetches, 0 network requests.');

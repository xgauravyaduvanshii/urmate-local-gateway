// Urmate Local Gateway JS SDK — MIT (c) Gaurav Kumar Yadav, https://urmate.tech
export class GatewayClient {
  constructor({ baseUrl = 'http://127.0.0.1:10100', apiKey = '' } = {}) { this.baseUrl = baseUrl.replace(/\/$/,''); this.apiKey = apiKey; }
  headers() { return { 'Content-Type':'application/json', ...(this.apiKey?{Authorization:`Bearer ${this.apiKey}`}:{}) }; }
  async models() { const r = await fetch(`${this.baseUrl}/v1/models`,{headers:this.headers()}); return r.json(); }
  async chat({ model, messages, tools, stream=false, ...rest }) {
    const r = await fetch(`${this.baseUrl}/v1/chat/completions`,{method:'POST',headers:this.headers(),body:JSON.stringify({model,messages,tools,stream,...rest})});
    if (stream) return r.body; return r.json();
  }
  async responses(body) { const r = await fetch(`${this.baseUrl}/v1/responses`,{method:'POST',headers:this.headers(),body:JSON.stringify(body)}); return r.json(); }
  async messages(body) { const r = await fetch(`${this.baseUrl}/v1/messages`,{method:'POST',headers:{...this.headers(),'x-api-key':this.apiKey},body:JSON.stringify(body)}); return r.json(); }
  async health() { const r = await fetch(`${this.baseUrl}/healthz`); return r.json(); }
}
export default GatewayClient;

'use strict';
const { uid, safeJsonParse } = require('./util');

/* ------------------------------------------------------------------ *
 * Canonical internal format
 * request:  { model, system, messages:[{role,content:[part]}], tools,
 *             toolChoice, temperature, topP, maxTokens, stop, stream, extra }
 * part:     {type:'text',text} | {type:'image',url?,data?,mediaType?}
 *           | {type:'tool_use',id,name,input} | {type:'tool_result',toolUseId,content,isError}
 * response: { id, model, text, toolCalls:[{id,name,arguments}], finishReason, usage }
 * ------------------------------------------------------------------ */

function textOf(content) {
  if (typeof content === 'string') return content;
  if (Array.isArray(content)) {
    return content.map((c) => (typeof c === 'string' ? c : (c && (c.text || '')) || '')).join('');
  }
  return '';
}

/* ---------------- client request -> canonical ---------------- */

function parseChatRequest(body) {
  const req = baseRequest(body);
  const systems = [];
  for (const m of body.messages || []) {
    const role = m.role || 'user';
    if (role === 'system' || role === 'developer') { systems.push(textOf(m.content)); continue; }
    if (role === 'tool' || role === 'function') {
      req.messages.push({ role: 'tool', content: [{ type: 'tool_result', toolUseId: m.tool_call_id || m.name || '', content: textOf(m.content) }] });
      continue;
    }
    const parts = [];
    if (typeof m.content === 'string') { if (m.content) parts.push({ type: 'text', text: m.content }); }
    else if (Array.isArray(m.content)) {
      for (const c of m.content) {
        if (!c) continue;
        if (c.type === 'text' || c.type === 'input_text' || c.type === 'output_text') parts.push({ type: 'text', text: c.text || '' });
        else if (c.type === 'image_url') parts.push(imagePart(c.image_url && (c.image_url.url || c.image_url)));
        else if (c.type === 'input_image') parts.push(imagePart(c.image_url));
      }
    }
    if (role === 'assistant' && Array.isArray(m.tool_calls)) {
      for (const tc of m.tool_calls) {
        const fn = tc.function || tc;
        parts.push({ type: 'tool_use', id: tc.id || uid('call'), name: fn.name || '', input: safeJsonParse(fn.arguments || '{}', {}) });
      }
    }
    req.messages.push({ role: role === 'assistant' ? 'assistant' : 'user', content: parts });
  }
  req.system = systems.filter(Boolean).join('\n\n');
  req.tools = normalizeTools(body.tools);
  req.toolChoice = normalizeToolChoice(body.tool_choice);
  req.maxTokens = body.max_tokens ?? body.max_completion_tokens ?? null;
  return req;
}

function parseResponsesRequest(body) {
  const req = baseRequest(body);
  req.system = typeof body.instructions === 'string' ? body.instructions : textOf(body.instructions);
  const input = body.input;
  const pushMsg = (role, parts) => {
    if (role === 'system' || role === 'developer') {
      req.system = [req.system, parts.map((p) => p.text || '').join('')].filter(Boolean).join('\n\n');
    } else {
      req.messages.push({ role: role === 'assistant' ? 'assistant' : 'user', content: parts });
    }
  };
  if (typeof input === 'string') pushMsg('user', [{ type: 'text', text: input }]);
  else if (Array.isArray(input)) {
    for (const item of input) {
      if (!item) continue;
      if (typeof item === 'string') { pushMsg('user', [{ type: 'text', text: item }]); continue; }
      if (item.type === 'function_call') {
        req.messages.push({ role: 'assistant', content: [{ type: 'tool_use', id: item.call_id || item.id || uid('call'), name: item.name || '', input: safeJsonParse(item.arguments || '{}', {}) }] });
        continue;
      }
      if (item.type === 'function_call_output') {
        req.messages.push({ role: 'tool', content: [{ type: 'tool_result', toolUseId: item.call_id || '', content: typeof item.output === 'string' ? item.output : JSON.stringify(item.output ?? '') }] });
        continue;
      }
      // message item (type:'message' or bare {role,content})
      const parts = [];
      const content = item.content;
      if (typeof content === 'string') parts.push({ type: 'text', text: content });
      else if (Array.isArray(content)) {
        for (const c of content) {
          if (!c) continue;
          if (typeof c === 'string') parts.push({ type: 'text', text: c });
          else if (c.type === 'input_text' || c.type === 'output_text' || c.type === 'text') parts.push({ type: 'text', text: c.text || '' });
          else if (c.type === 'input_image') parts.push(imagePart(c.image_url));
          else if (c.type === 'image_url') parts.push(imagePart(c.image_url && (c.image_url.url || c.image_url)));
        }
      }
      pushMsg(item.role || 'user', parts);
    }
  }
  req.tools = normalizeTools(body.tools);
  req.toolChoice = normalizeToolChoice(body.tool_choice);
  req.maxTokens = body.max_output_tokens ?? body.max_tokens ?? null;
  if (body.reasoning && body.reasoning.effort) req.extra.reasoningEffort = body.reasoning.effort;
  return req;
}

function parseAnthropicRequest(body) {
  const req = baseRequest(body);
  req.system = textOf(body.system);
  for (const m of body.messages || []) {
    const parts = [];
    if (typeof m.content === 'string') parts.push({ type: 'text', text: m.content });
    else if (Array.isArray(m.content)) {
      for (const c of m.content) {
        if (!c) continue;
        if (c.type === 'text') parts.push({ type: 'text', text: c.text || '' });
        else if (c.type === 'image' && c.source) {
          if (c.source.type === 'base64') parts.push({ type: 'image', data: c.source.data, mediaType: c.source.media_type });
          else if (c.source.type === 'url') parts.push({ type: 'image', url: c.source.url });
        } else if (c.type === 'tool_use') {
          parts.push({ type: 'tool_use', id: c.id || uid('toolu'), name: c.name || '', input: c.input || {} });
        } else if (c.type === 'tool_result') {
          parts.push({ type: 'tool_result', toolUseId: c.tool_use_id || '', content: textOf(c.content), isError: !!c.is_error });
        }
      }
    }
    const onlyResults = parts.length && parts.every((p) => p.type === 'tool_result');
    req.messages.push({ role: onlyResults ? 'tool' : (m.role === 'assistant' ? 'assistant' : 'user'), content: parts });
  }
  req.tools = (body.tools || []).map((t) => ({
    name: t.name, description: t.description || '', parameters: t.input_schema || t.parameters || { type: 'object', properties: {} },
  })).filter((t) => t.name);
  const tc = body.tool_choice;
  if (tc && typeof tc === 'object') {
    req.toolChoice = tc.type === 'tool' ? { name: tc.name } : tc.type === 'any' ? 'required' : tc.type === 'none' ? 'none' : 'auto';
  }
  req.maxTokens = body.max_tokens ?? null;
  return req;
}

function baseRequest(body) {
  return {
    model: body.model || '',
    system: '', messages: [], tools: [], toolChoice: null,
    temperature: body.temperature ?? null,
    topP: body.top_p ?? null,
    maxTokens: null,
    stop: body.stop ?? body.stop_sequences ?? null,
    stream: !!body.stream,
    extra: {
      frequencyPenalty: body.frequency_penalty ?? null,
      presencePenalty: body.presence_penalty ?? null,
      seed: body.seed ?? null,
      responseFormat: body.response_format ?? null,
      reasoningEffort: body.reasoning_effort ?? null,
    },
  };
}

function imagePart(url) {
  if (!url) return { type: 'text', text: '' };
  const m = /^data:([^;]+);base64,(.*)$/s.exec(url);
  if (m) return { type: 'image', mediaType: m[1], data: m[2], url };
  return { type: 'image', url };
}
function imageUrlOf(part) {
  if (part.url) return part.url;
  if (part.data) return `data:${part.mediaType || 'image/png'};base64,${part.data}`;
  return '';
}

function normalizeTools(tools) {
  if (!Array.isArray(tools)) return [];
  return tools.map((t) => {
    const fn = t.function || t;
    return {
      name: fn.name, description: fn.description || '',
      parameters: fn.parameters || fn.input_schema || { type: 'object', properties: {} },
    };
  }).filter((t) => t.name);
}
function normalizeToolChoice(tc) {
  if (!tc) return null;
  if (typeof tc === 'string') return tc; // auto | none | required
  if (tc.type === 'function') return { name: (tc.function && tc.function.name) || tc.name };
  if (tc.name) return { name: tc.name };
  return null;
}
function parseClientRequest(format, body) {
  if (format === 'responses') return parseResponsesRequest(body);
  if (format === 'anthropic') return parseAnthropicRequest(body);
  return parseChatRequest(body);
}

/* ---------------- canonical -> upstream payload ---------------- */

function buildUpstreamPayload(adapter, req, model) {
  if (adapter === 'anthropic') return buildAnthropicPayload(req, model);
  if (adapter === 'responses') return buildResponsesPayload(req, model);
  if (adapter === 'gemini') return buildGeminiPayload(req, model);
  return buildChatPayload(req, model);
}

function buildChatPayload(req, model) {
  const messages = [];
  if (req.system) messages.push({ role: 'system', content: req.system });
  for (const m of req.messages) {
    if (m.role === 'tool') {
      for (const p of m.content.filter((x) => x.type === 'tool_result')) {
        messages.push({ role: 'tool', tool_call_id: p.toolUseId, content: p.content || '' });
      }
      continue;
    }
    const textParts = m.content.filter((p) => p.type === 'text');
    const images = m.content.filter((p) => p.type === 'image');
    const toolUses = m.content.filter((p) => p.type === 'tool_use');
    const results = m.content.filter((p) => p.type === 'tool_result');
    for (const r of results) messages.push({ role: 'tool', tool_call_id: r.toolUseId, content: r.content || '' });
    if (!textParts.length && !images.length && !toolUses.length) continue;
    const msg = { role: m.role };
    if (images.length) {
      msg.content = [
        ...textParts.map((p) => ({ type: 'text', text: p.text })),
        ...images.map((p) => ({ type: 'image_url', image_url: { url: imageUrlOf(p) } })),
      ];
    } else {
      msg.content = textParts.map((p) => p.text).join('') || null;
    }
    if (toolUses.length) {
      msg.tool_calls = toolUses.map((p) => ({
        id: p.id, type: 'function',
        function: { name: p.name, arguments: JSON.stringify(p.input || {}) },
      }));
      if (msg.content === null) msg.content = '';
    }
    messages.push(msg);
  }
  const out = { model, messages, stream: req.stream };
  if (req.temperature != null) out.temperature = req.temperature;
  if (req.topP != null) out.top_p = req.topP;
  if (req.maxTokens != null) out.max_tokens = req.maxTokens;
  if (req.stop) out.stop = req.stop;
  if (req.extra.frequencyPenalty != null) out.frequency_penalty = req.extra.frequencyPenalty;
  if (req.extra.presencePenalty != null) out.presence_penalty = req.extra.presencePenalty;
  if (req.extra.seed != null) out.seed = req.extra.seed;
  if (req.extra.responseFormat) out.response_format = req.extra.responseFormat;
  if (req.extra.reasoningEffort) out.reasoning_effort = req.extra.reasoningEffort;
  if (req.tools.length) {
    out.tools = req.tools.map((t) => ({ type: 'function', function: { name: t.name, description: t.description, parameters: t.parameters } }));
    if (req.toolChoice) out.tool_choice = typeof req.toolChoice === 'string' ? req.toolChoice : { type: 'function', function: { name: req.toolChoice.name } };
  }
  return out;
}

function buildResponsesPayload(req, model) {
  const input = [];
  for (const m of req.messages) {
    if (m.role === 'tool') {
      for (const p of m.content.filter((x) => x.type === 'tool_result')) {
        input.push({ type: 'function_call_output', call_id: p.toolUseId, output: p.content || '' });
      }
      continue;
    }
    const parts = [];
    for (const p of m.content) {
      if (p.type === 'text') parts.push({ type: m.role === 'assistant' ? 'output_text' : 'input_text', text: p.text });
      else if (p.type === 'image') parts.push({ type: 'input_image', image_url: imageUrlOf(p) });
      else if (p.type === 'tool_use') input.push({ type: 'function_call', call_id: p.id, name: p.name, arguments: JSON.stringify(p.input || {}) });
      else if (p.type === 'tool_result') input.push({ type: 'function_call_output', call_id: p.toolUseId, output: p.content || '' });
    }
    if (parts.length) input.push({ type: 'message', role: m.role, content: parts });
  }
  const out = { model, input, stream: req.stream };
  if (req.system) out.instructions = req.system;
  if (req.temperature != null) out.temperature = req.temperature;
  if (req.topP != null) out.top_p = req.topP;
  if (req.maxTokens != null) out.max_output_tokens = req.maxTokens;
  if (req.extra.reasoningEffort) out.reasoning = { effort: req.extra.reasoningEffort };
  if (req.tools.length) {
    out.tools = req.tools.map((t) => ({ type: 'function', name: t.name, description: t.description, parameters: t.parameters }));
    if (req.toolChoice) out.tool_choice = typeof req.toolChoice === 'string' ? req.toolChoice : { type: 'function', name: req.toolChoice.name };
  }
  return out;
}

function buildAnthropicPayload(req, model) {
  const messages = [];
  for (const m of req.messages) {
    const blocks = [];
    for (const p of m.content) {
      if (p.type === 'text' && p.text) blocks.push({ type: 'text', text: p.text });
      else if (p.type === 'image') {
        blocks.push(p.data
          ? { type: 'image', source: { type: 'base64', media_type: p.mediaType || 'image/png', data: p.data } }
          : { type: 'image', source: { type: 'url', url: p.url } });
      } else if (p.type === 'tool_use') blocks.push({ type: 'tool_use', id: p.id, name: p.name, input: p.input || {} });
      else if (p.type === 'tool_result') blocks.push({ type: 'tool_result', tool_use_id: p.toolUseId, content: p.content || '', ...(p.isError ? { is_error: true } : {}) });
    }
    if (!blocks.length) continue;
    const role = m.role === 'assistant' ? 'assistant' : 'user';
    const last = messages[messages.length - 1];
    if (last && last.role === role) last.content.push(...blocks);
    else messages.push({ role, content: blocks });
  }
  const out = { model, messages, max_tokens: req.maxTokens || 4096, stream: req.stream };
  if (req.system) out.system = req.system;
  if (req.temperature != null) out.temperature = req.temperature;
  if (req.topP != null) out.top_p = req.topP;
  if (req.stop) out.stop_sequences = Array.isArray(req.stop) ? req.stop : [req.stop];
  if (req.tools.length) {
    out.tools = req.tools.map((t) => ({ name: t.name, description: t.description, input_schema: t.parameters }));
    if (req.toolChoice) {
      out.tool_choice = typeof req.toolChoice === 'string'
        ? { type: req.toolChoice === 'required' ? 'any' : req.toolChoice }
        : { type: 'tool', name: req.toolChoice.name };
    }
  }
  return out;
}

function sanitizeGeminiSchema(schema) {
  if (!schema || typeof schema !== 'object') return { type: 'object', properties: {} };
  const drop = new Set(['additionalProperties', '$schema', 'examples', 'format', 'default']);
  const out = {};
  for (const [k, v] of Object.entries(schema)) {
    if (drop.has(k)) continue;
    if (k === 'properties' && v && typeof v === 'object') {
      out.properties = {};
      for (const [pk, pv] of Object.entries(v)) out.properties[pk] = sanitizeGeminiSchema(pv);
    } else if (k === 'items') out.items = sanitizeGeminiSchema(v);
    else if (Array.isArray(v) && (k === 'anyOf' || k === 'oneOf' || k === 'allOf')) out[k] = v.map(sanitizeGeminiSchema);
    else out[k] = v;
  }
  return out;
}

function buildGeminiPayload(req, model) {
  const contents = [];
  for (const m of req.messages) {
    const parts = [];
    for (const p of m.content) {
      if (p.type === 'text' && p.text) parts.push({ text: p.text });
      else if (p.type === 'image' && p.data) parts.push({ inlineData: { mimeType: p.mediaType || 'image/png', data: p.data } });
      else if (p.type === 'image' && p.url) parts.push({ text: `[image: ${p.url}]` });
      else if (p.type === 'tool_use') parts.push({ functionCall: { name: p.name, args: p.input || {} } });
      else if (p.type === 'tool_result') {
        parts.push({ functionResponse: { name: p.toolUseId || 'tool', response: { result: p.content || '' } } });
      }
    }
    if (!parts.length) continue;
    const role = m.role === 'assistant' ? 'model' : 'user';
    const last = contents[contents.length - 1];
    if (last && last.role === role) last.parts.push(...parts);
    else contents.push({ role, parts });
  }
  const out = { contents };
  if (req.system) out.systemInstruction = { parts: [{ text: req.system }] };
  const gen = {};
  if (req.temperature != null) gen.temperature = req.temperature;
  if (req.topP != null) gen.topP = req.topP;
  if (req.maxTokens != null) gen.maxOutputTokens = req.maxTokens;
  if (req.stop) gen.stopSequences = Array.isArray(req.stop) ? req.stop : [req.stop];
  if (Object.keys(gen).length) out.generationConfig = gen;
  if (req.tools.length) {
    out.tools = [{ functionDeclarations: req.tools.map((t) => ({
      name: t.name, description: t.description, parameters: sanitizeGeminiSchema(t.parameters),
    })) }];
    if (req.toolChoice) {
      const mode = req.toolChoice === 'none' ? 'NONE' : req.toolChoice === 'auto' ? 'AUTO' : 'ANY';
      out.toolConfig = { functionCallingConfig: { mode, ...(typeof req.toolChoice === 'object' ? { allowedFunctionNames: [req.toolChoice.name] } : {}) } };
    }
  }
  return out;
}

/* ---------------- upstream response -> canonical ---------------- */

function usageOf(u) {
  if (!u) return null;
  const prompt = u.prompt_tokens ?? u.input_tokens ?? u.promptTokenCount ?? null;
  const completion = u.completion_tokens ?? u.output_tokens ?? u.candidatesTokenCount ?? null;
  const total = u.total_tokens ?? u.totalTokenCount ?? ((prompt || 0) + (completion || 0) || null);
  if (prompt == null && completion == null && total == null) return null;
  return { promptTokens: prompt || 0, completionTokens: completion || 0, totalTokens: total || 0 };
}

function parseUpstreamResponse(adapter, data, fallbackModel) {
  const res = { id: (data && data.id) || uid('chatcmpl'), model: (data && data.model) || fallbackModel, text: '', toolCalls: [], finishReason: 'stop', usage: usageOf(data && (data.usage || data.usageMetadata)) };
  if (!data) return res;
  if (adapter === 'anthropic') {
    for (const b of data.content || []) {
      if (b.type === 'text') res.text += b.text || '';
      else if (b.type === 'tool_use') res.toolCalls.push({ id: b.id || uid('toolu'), name: b.name || '', arguments: JSON.stringify(b.input || {}) });
    }
    res.finishReason = data.stop_reason === 'tool_use' ? 'tool_calls' : data.stop_reason === 'max_tokens' ? 'length' : 'stop';
  } else if (adapter === 'responses') {
    for (const item of data.output || []) {
      if (item.type === 'message') {
        for (const c of item.content || []) if (c.type === 'output_text' || c.type === 'text') res.text += c.text || '';
      } else if (item.type === 'function_call') {
        res.toolCalls.push({ id: item.call_id || item.id || uid('call'), name: item.name || '', arguments: item.arguments || '{}' });
      }
    }
    if (!res.text && typeof data.output_text === 'string') res.text = data.output_text;
    res.finishReason = res.toolCalls.length ? 'tool_calls' : data.status === 'incomplete' ? 'length' : 'stop';
  } else if (adapter === 'gemini') {
    const cand = (data.candidates || [])[0] || {};
    for (const part of (cand.content && cand.content.parts) || []) {
      if (part.text) res.text += part.text;
      else if (part.functionCall) res.toolCalls.push({ id: uid('call'), name: part.functionCall.name || '', arguments: JSON.stringify(part.functionCall.args || {}) });
    }
    res.finishReason = res.toolCalls.length ? 'tool_calls'
      : cand.finishReason === 'MAX_TOKENS' ? 'length'
      : cand.finishReason === 'SAFETY' || cand.finishReason === 'RECITATION' ? 'content_filter' : 'stop';
  } else { // openai-chat
    const choice = (data.choices || [])[0] || {};
    const msg = choice.message || {};
    res.text = typeof msg.content === 'string' ? msg.content : textOf(msg.content);
    for (const tc of msg.tool_calls || []) {
      const fn = tc.function || tc;
      res.toolCalls.push({ id: tc.id || uid('call'), name: fn.name || '', arguments: fn.arguments || '{}' });
    }
    res.finishReason = choice.finish_reason || (res.toolCalls.length ? 'tool_calls' : 'stop');
  }
  if (res.toolCalls.length && res.finishReason === 'stop') res.finishReason = 'tool_calls';
  return res;
}

/* ---------------- canonical -> client response ---------------- */

function buildClientResponse(format, res, displayModel) {
  const usage = res.usage || { promptTokens: 0, completionTokens: 0, totalTokens: 0 };
  if (format === 'anthropic') {
    const content = [];
    if (res.text) content.push({ type: 'text', text: res.text });
    for (const tc of res.toolCalls) {
      content.push({ type: 'tool_use', id: tc.id, name: tc.name, input: safeJsonParse(tc.arguments || '{}', {}) });
    }
    if (!content.length) content.push({ type: 'text', text: '' });
    return {
      id: res.id.startsWith('msg_') ? res.id : uid('msg'), type: 'message', role: 'assistant',
      model: displayModel, content,
      stop_reason: res.finishReason === 'tool_calls' ? 'tool_use' : res.finishReason === 'length' ? 'max_tokens' : 'end_turn',
      stop_sequence: null,
      usage: { input_tokens: usage.promptTokens, output_tokens: usage.completionTokens },
    };
  }
  if (format === 'responses') {
    const output = [];
    if (res.text || !res.toolCalls.length) {
      output.push({
        type: 'message', id: uid('msg'), status: 'completed', role: 'assistant',
        content: [{ type: 'output_text', text: res.text, annotations: [] }],
      });
    }
    for (const tc of res.toolCalls) {
      output.push({ type: 'function_call', id: uid('fc'), call_id: tc.id, name: tc.name, arguments: tc.arguments || '{}', status: 'completed' });
    }
    return {
      id: res.id.startsWith('resp_') ? res.id : uid('resp'), object: 'response',
      created_at: Math.floor(Date.now() / 1000),
      status: res.finishReason === 'length' ? 'incomplete' : 'completed',
      model: displayModel, output, output_text: res.text,
      usage: { input_tokens: usage.promptTokens, output_tokens: usage.completionTokens, total_tokens: usage.totalTokens },
    };
  }
  // chat
  const message = { role: 'assistant', content: res.text || null };
  if (res.toolCalls.length) {
    message.tool_calls = res.toolCalls.map((tc) => ({
      id: tc.id, type: 'function', function: { name: tc.name, arguments: tc.arguments || '{}' },
    }));
    if (!res.text) message.content = null;
  }
  return {
    id: res.id.startsWith('chatcmpl') ? res.id : uid('chatcmpl'),
    object: 'chat.completion', created: Math.floor(Date.now() / 1000), model: displayModel,
    choices: [{ index: 0, message, finish_reason: res.finishReason }],
    usage: { prompt_tokens: usage.promptTokens, completion_tokens: usage.completionTokens, total_tokens: usage.totalTokens },
  };
}

function buildClientError(format, status, message, type) {
  if (format === 'anthropic') {
    return { type: 'error', error: { type: type || (status === 401 ? 'authentication_error' : 'api_error'), message } };
  }
  return { error: { message, type: type || 'api_error', code: status, param: null } };
}

/* ---------------- streaming ----------------
 * parseStreamEvent(adapter, eventName, data) -> canonical deltas:
 *   {type:'text', text} {type:'tool', index, id, name, argsDelta}
 *   {type:'finish', finishReason, usage} {type:'usage', usage}
 */
function parseStreamEvent(adapter, eventName, data) {
  if (!data || typeof data !== 'object') return [];
  const out = [];
  if (adapter === 'anthropic') {
    if (eventName === 'message_start' && data.message) {
      const u = usageOf(data.message.usage); if (u) out.push({ type: 'usage', usage: u });
    } else if (eventName === 'content_block_start' && data.content_block && data.content_block.type === 'tool_use') {
      out.push({ type: 'tool', index: data.index, id: data.content_block.id, name: data.content_block.name, argsDelta: '' });
    } else if (eventName === 'content_block_delta' && data.delta) {
      if (data.delta.type === 'text_delta') out.push({ type: 'text', text: data.delta.text || '' });
      else if (data.delta.type === 'input_json_delta') out.push({ type: 'tool', index: data.index, argsDelta: data.delta.partial_json || '' });
    } else if (eventName === 'message_delta') {
      const sr = data.delta && data.delta.stop_reason;
      out.push({
        type: 'finish',
        finishReason: sr === 'tool_use' ? 'tool_calls' : sr === 'max_tokens' ? 'length' : 'stop',
        usage: usageOf(data.usage),
      });
    } else if (eventName === 'error') {
      out.push({ type: 'error', message: (data.error && data.error.message) || 'upstream error' });
    }
    return out;
  }
  if (adapter === 'responses') {
    if (eventName === 'response.output_text.delta') out.push({ type: 'text', text: data.delta || '' });
    else if (eventName === 'response.output_item.added' && data.item && data.item.type === 'function_call') {
      out.push({ type: 'tool', index: data.output_index, id: data.item.call_id || data.item.id, name: data.item.name, argsDelta: '' });
    } else if (eventName === 'response.function_call_arguments.delta') {
      out.push({ type: 'tool', index: data.output_index, argsDelta: data.delta || '' });
    } else if (eventName === 'response.completed' || eventName === 'response.incomplete') {
      const r = data.response || {};
      const hasTools = (r.output || []).some((i) => i.type === 'function_call');
      out.push({
        type: 'finish',
        finishReason: hasTools ? 'tool_calls' : eventName === 'response.incomplete' ? 'length' : 'stop',
        usage: usageOf(r.usage),
      });
    } else if (eventName === 'error' || eventName === 'response.failed') {
      out.push({ type: 'error', message: (data.error && data.error.message) || (data.response && data.response.error && data.response.error.message) || 'upstream error' });
    }
    return out;
  }
  if (adapter === 'gemini') {
    const cand = (data.candidates || [])[0] || {};
    for (const part of (cand.content && cand.content.parts) || []) {
      if (part.text) out.push({ type: 'text', text: part.text });
      else if (part.functionCall) {
        out.push({ type: 'tool', index: null, id: uid('call'), name: part.functionCall.name || '', argsDelta: JSON.stringify(part.functionCall.args || {}) });
      }
    }
    const u = usageOf(data.usageMetadata);
    if (cand.finishReason) {
      out.push({
        type: 'finish',
        finishReason: cand.finishReason === 'MAX_TOKENS' ? 'length' : cand.finishReason === 'SAFETY' ? 'content_filter' : 'stop',
        usage: u,
      });
    } else if (u) out.push({ type: 'usage', usage: u });
    return out;
  }
  // openai-chat chunk
  const choice = (data.choices || [])[0];
  if (choice) {
    const delta = choice.delta || {};
    if (delta.content) out.push({ type: 'text', text: typeof delta.content === 'string' ? delta.content : textOf(delta.content) });
    for (const tc of delta.tool_calls || []) {
      const fn = tc.function || {};
      out.push({ type: 'tool', index: tc.index ?? 0, id: tc.id, name: fn.name, argsDelta: fn.arguments || '' });
    }
    if (choice.finish_reason) out.push({ type: 'finish', finishReason: choice.finish_reason, usage: usageOf(data.usage) });
  } else if (data.usage) {
    out.push({ type: 'usage', usage: usageOf(data.usage) });
  }
  if (data.error) out.push({ type: 'error', message: data.error.message || 'upstream error' });
  return out;
}

/** Writes canonical deltas to the client in its own SSE dialect. */
class ClientStreamWriter {
  constructor(format, res, displayModel) {
    this.format = format; this.res = res; this.model = displayModel;
    this.id = format === 'anthropic' ? uid('msg') : format === 'responses' ? uid('resp') : uid('chatcmpl');
    this.created = Math.floor(Date.now() / 1000);
    this.text = ''; this.tools = new Map(); // key -> {index,id,name,args,blockIndex,outputIndex}
    this.nextToolIndex = 0; this.seq = 0;
    this.anthropicBlock = -1; this.anthropicBlockKind = null;
    this.responsesTextStarted = false;
    this.finished = false;
  }
  send(event, obj) {
    if (event) this.res.write(`event: ${event}\n`);
    this.res.write(`data: ${typeof obj === 'string' ? obj : JSON.stringify(obj)}\n\n`);
  }
  start() {
    if (this.format === 'anthropic') {
      this.send('message_start', { type: 'message_start', message: {
        id: this.id, type: 'message', role: 'assistant', model: this.model, content: [],
        stop_reason: null, stop_sequence: null, usage: { input_tokens: 0, output_tokens: 0 },
      } });
      this.send('ping', { type: 'ping' });
    } else if (this.format === 'responses') {
      this.send('response.created', { type: 'response.created', sequence_number: this.seq++, response: this.responseObject('in_progress') });
      this.send('response.in_progress', { type: 'response.in_progress', sequence_number: this.seq++, response: this.responseObject('in_progress') });
    } else {
      this.chatChunk({ role: 'assistant', content: '' }, null);
    }
  }
  chatChunk(delta, finishReason) {
    this.send(null, {
      id: this.id, object: 'chat.completion.chunk', created: this.created, model: this.model,
      choices: [{ index: 0, delta, finish_reason: finishReason }],
    });
  }
  responseObject(status, usage) {
    const output = [];
    if (this.text || !this.tools.size) {
      output.push({ type: 'message', id: `${this.id}_msg`, status: status === 'completed' ? 'completed' : 'in_progress', role: 'assistant', content: [{ type: 'output_text', text: this.text, annotations: [] }] });
    }
    for (const t of this.tools.values()) {
      output.push({ type: 'function_call', id: t.fcId, call_id: t.id, name: t.name, arguments: t.args, status: status === 'completed' ? 'completed' : 'in_progress' });
    }
    const obj = { id: this.id, object: 'response', created_at: this.created, status, model: this.model, output, output_text: this.text };
    if (usage) obj.usage = { input_tokens: usage.promptTokens || 0, output_tokens: usage.completionTokens || 0, total_tokens: usage.totalTokens || 0 };
    return obj;
  }
  toolState(delta) {
    let key = delta.index != null ? `i${delta.index}` : null;
    if (key && this.tools.has(key)) return this.tools.get(key);
    if (delta.id) {
      for (const t of this.tools.values()) if (t.id === delta.id) return t;
    }
    const t = {
      index: this.nextToolIndex++, id: delta.id || uid('call'), name: delta.name || '',
      args: '', fcId: uid('fc'), blockIndex: null, outputIndex: null, started: false,
    };
    this.tools.set(key || `i${t.index}`, t);
    return t;
  }
  delta(d) {
    if (d.type === 'text' && d.text) {
      this.text += d.text;
      if (this.format === 'chat') this.chatChunk({ content: d.text }, null);
      else if (this.format === 'anthropic') {
        if (this.anthropicBlockKind !== 'text') {
          this.closeAnthropicBlock();
          this.anthropicBlock++; this.anthropicBlockKind = 'text';
          this.send('content_block_start', { type: 'content_block_start', index: this.anthropicBlock, content_block: { type: 'text', text: '' } });
        }
        this.send('content_block_delta', { type: 'content_block_delta', index: this.anthropicBlock, delta: { type: 'text_delta', text: d.text } });
      } else { // responses
        if (!this.responsesTextStarted) {
          this.responsesTextStarted = true;
          this.send('response.output_item.added', { type: 'response.output_item.added', sequence_number: this.seq++, output_index: 0, item: { type: 'message', id: `${this.id}_msg`, status: 'in_progress', role: 'assistant', content: [] } });
          this.send('response.content_part.added', { type: 'response.content_part.added', sequence_number: this.seq++, item_id: `${this.id}_msg`, output_index: 0, content_index: 0, part: { type: 'output_text', text: '', annotations: [] } });
        }
        this.send('response.output_text.delta', { type: 'response.output_text.delta', sequence_number: this.seq++, item_id: `${this.id}_msg`, output_index: 0, content_index: 0, delta: d.text });
      }
    } else if (d.type === 'tool') {
      const t = this.toolState(d);
      if (d.id) t.id = d.id;
      if (d.name) t.name = d.name;
      if (d.argsDelta) t.args += d.argsDelta;
      if (this.format === 'chat') {
        const tc = { index: t.index, function: {} };
        if (!t.started) { tc.id = t.id; tc.type = 'function'; tc.function.name = t.name; t.started = true; }
        if (d.argsDelta) tc.function.arguments = d.argsDelta;
        this.chatChunk({ tool_calls: [tc] }, null);
      } else if (this.format === 'anthropic') {
        if (!t.started) {
          this.closeAnthropicBlock();
          this.anthropicBlock++; this.anthropicBlockKind = 'tool_use'; t.blockIndex = this.anthropicBlock; t.started = true;
          this.send('content_block_start', { type: 'content_block_start', index: t.blockIndex, content_block: { type: 'tool_use', id: t.id, name: t.name, input: {} } });
        }
        if (d.argsDelta) {
          this.send('content_block_delta', { type: 'content_block_delta', index: t.blockIndex, delta: { type: 'input_json_delta', partial_json: d.argsDelta } });
        }
      } else { // responses
        if (!t.started) {
          t.started = true;
          t.outputIndex = (this.responsesTextStarted || this.text ? 1 : 0) + t.index;
          this.send('response.output_item.added', { type: 'response.output_item.added', sequence_number: this.seq++, output_index: t.outputIndex, item: { type: 'function_call', id: t.fcId, call_id: t.id, name: t.name, arguments: '', status: 'in_progress' } });
        }
        if (d.argsDelta) {
          this.send('response.function_call_arguments.delta', { type: 'response.function_call_arguments.delta', sequence_number: this.seq++, item_id: t.fcId, output_index: t.outputIndex, delta: d.argsDelta });
        }
      }
    }
  }
  closeAnthropicBlock() {
    if (this.anthropicBlockKind) {
      this.send('content_block_stop', { type: 'content_block_stop', index: this.anthropicBlock });
      this.anthropicBlockKind = null;
    }
  }
  finish(finishReason, usage) {
    if (this.finished) return;
    this.finished = true;
    const reason = finishReason || (this.tools.size ? 'tool_calls' : 'stop');
    if (this.format === 'chat') {
      this.chatChunk({}, reason);
      this.send(null, '[DONE]');
    } else if (this.format === 'anthropic') {
      if (this.anthropicBlockKind === null && !this.text && !this.tools.size) {
        this.anthropicBlock = 0;
        this.send('content_block_start', { type: 'content_block_start', index: 0, content_block: { type: 'text', text: '' } });
        this.anthropicBlockKind = 'text';
      }
      this.closeAnthropicBlock();
      this.send('message_delta', { type: 'message_delta',
        delta: { stop_reason: reason === 'tool_calls' ? 'tool_use' : reason === 'length' ? 'max_tokens' : 'end_turn', stop_sequence: null },
        usage: { output_tokens: (usage && usage.completionTokens) || 0 } });
      this.send('message_stop', { type: 'message_stop' });
    } else {
      if (this.responsesTextStarted) {
        this.send('response.output_text.done', { type: 'response.output_text.done', sequence_number: this.seq++, item_id: `${this.id}_msg`, output_index: 0, content_index: 0, text: this.text });
        this.send('response.content_part.done', { type: 'response.content_part.done', sequence_number: this.seq++, item_id: `${this.id}_msg`, output_index: 0, content_index: 0, part: { type: 'output_text', text: this.text, annotations: [] } });
        this.send('response.output_item.done', { type: 'response.output_item.done', sequence_number: this.seq++, output_index: 0, item: { type: 'message', id: `${this.id}_msg`, status: 'completed', role: 'assistant', content: [{ type: 'output_text', text: this.text, annotations: [] }] } });
      }
      for (const t of this.tools.values()) {
        this.send('response.function_call_arguments.done', { type: 'response.function_call_arguments.done', sequence_number: this.seq++, item_id: t.fcId, output_index: t.outputIndex ?? t.index, arguments: t.args });
        this.send('response.output_item.done', { type: 'response.output_item.done', sequence_number: this.seq++, output_index: t.outputIndex ?? t.index, item: { type: 'function_call', id: t.fcId, call_id: t.id, name: t.name, arguments: t.args, status: 'completed' } });
      }
      const status = reason === 'length' ? 'incomplete' : 'completed';
      this.send(status === 'completed' ? 'response.completed' : 'response.incomplete', {
        type: status === 'completed' ? 'response.completed' : 'response.incomplete',
        sequence_number: this.seq++, response: this.responseObject(status, usage),
      });
    }
  }
  error(message) {
    if (this.format === 'anthropic') this.send('error', { type: 'error', error: { type: 'api_error', message } });
    else if (this.format === 'responses') this.send('error', { type: 'error', sequence_number: this.seq++, error: { message } });
    else { this.send(null, { error: { message, type: 'api_error' } }); this.send(null, '[DONE]'); }
    this.finished = true;
  }
}

module.exports = {
  parseClientRequest, buildUpstreamPayload, parseUpstreamResponse,
  buildClientResponse, buildClientError, parseStreamEvent, ClientStreamWriter, usageOf,
};

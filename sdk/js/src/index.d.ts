// Urmate Local Gateway JS/TS SDK types — MIT (c) Gaurav Kumar Yadav, urmate.tech
export declare const DEFAULT_BASE_URL: string;
export declare const SDK_VERSION: string;

export interface GatewayOptions {
  baseUrl?: string;
  apiKey?: string;
  adminKey?: string;
  fetch?: typeof fetch;
  timeoutMs?: number;
  headers?: Record<string, string>;
}
export interface RequestOptions { signal?: AbortSignal }
export type Json = Record<string, any>;

export declare class GatewayError extends Error {
  status: number; code: string | null; body: any; requestId: string | null;
  readonly isAuth: boolean; readonly isRateLimit: boolean; readonly isRetryable: boolean;
}

export interface ChatMessage { role: string; content: any; [k: string]: any }
export interface ChatRequest { model: string; messages: ChatMessage[]; stream?: boolean; tools?: any[]; [k: string]: any }
export interface ResponsesRequest { model: string; input: any; stream?: boolean; [k: string]: any }
export interface MessagesRequest { model: string; messages: ChatMessage[]; max_tokens: number; stream?: boolean; [k: string]: any }
export interface EmbeddingsRequest { model: string; input: string | string[]; [k: string]: any }
export interface ImageRequest { model: string; prompt: string; n?: number; size?: string; [k: string]: any }

export interface Crud<T = Json> {
  list(params?: Json, opts?: RequestOptions): Promise<any>;
  get(id: string, opts?: RequestOptions): Promise<T>;
  create(body: Json, opts?: RequestOptions): Promise<T>;
  update(id: string, body: Json, opts?: RequestOptions): Promise<T>;
  patch(id: string, body: Json, opts?: RequestOptions): Promise<T>;
  delete(id: string, opts?: RequestOptions): Promise<any>;
}

export declare class GatewayClient {
  constructor(opts?: GatewayOptions);
  baseUrl: string; apiKey: string; adminKey: string; timeoutMs: number;
  chat: ((body: ChatRequest, opts?: RequestOptions) => Promise<any>) & {
    create(body: ChatRequest, opts?: RequestOptions): Promise<any>;
    stream(body: ChatRequest, opts?: RequestOptions): AsyncGenerator<any>;
  };
  responses: ((body: ResponsesRequest, opts?: RequestOptions) => Promise<any>) & {
    create(body: ResponsesRequest, opts?: RequestOptions): Promise<any>;
    stream(body: ResponsesRequest, opts?: RequestOptions): AsyncGenerator<any>;
  };
  messages: ((body: MessagesRequest, opts?: RequestOptions) => Promise<any>) & {
    create(body: MessagesRequest, opts?: RequestOptions): Promise<any>;
    stream(body: MessagesRequest, opts?: RequestOptions): AsyncGenerator<any>;
  };
  embeddings: ((body: EmbeddingsRequest, opts?: RequestOptions) => Promise<any>) & {
    create(body: EmbeddingsRequest, opts?: RequestOptions): Promise<any>;
  };
  images: {
    generate(body: ImageRequest, opts?: RequestOptions): Promise<any>;
    edit(body: Json, opts?: RequestOptions): Promise<any>;
  };
  models: ((opts?: RequestOptions) => Promise<any>) & {
    list(opts?: RequestOptions): Promise<any>;
    retrieve(id: string, opts?: RequestOptions): Promise<any>;
  };
  management: {
    providers: Crud & { test(id: string, body?: Json, opts?: RequestOptions): Promise<any> };
    combos: Crud;
    keys: Crud;
    bridges: {
      list(opts?: RequestOptions): Promise<any>;
      get(id: string, opts?: RequestOptions): Promise<any>;
      apply(id: string, body?: Json, opts?: RequestOptions): Promise<any>;
      restore(id: string, body?: Json, opts?: RequestOptions): Promise<any>;
    };
    usage(params?: Json, opts?: RequestOptions): Promise<any>;
    logs(params?: Json, opts?: RequestOptions): Promise<any>;
    system(opts?: RequestOptions): Promise<any>;
  };
  health(opts?: RequestOptions): Promise<any>;
  ready(opts?: RequestOptions): Promise<any>;
  request(method: string, path: string, body?: any, opts?: RequestOptions): Promise<any>;
}
export default GatewayClient;

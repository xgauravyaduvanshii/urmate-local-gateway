export interface GatewayOptions { baseUrl?: string; apiKey?: string }
export declare class GatewayClient {
  constructor(opts?: GatewayOptions);
  models(): Promise<any>; chat(body: any): Promise<any>; responses(body: any): Promise<any>; messages(body: any): Promise<any>; health(): Promise<any>;
}
export default GatewayClient;

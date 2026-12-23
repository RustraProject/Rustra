export class Client {
  constructor(private readonly base: string) {}
  private call(method: string, path: string, query: string, body: string | null): Promise<Response> {
    const url = this.base.replace(/\/+$/, "") + path + (query ? "?" + query : "");
    return fetch(url, { method, body, signal: AbortSignal.timeout(10000),
      headers: body === null ? {} : { "content-type": "application/json" } });
  }
  list_users(query: string): Promise<Response> { return this.call("GET", "/users", query, null); }
  create_user(json: string): Promise<Response> { return this.call("POST", "/users", "", json); }
  get_user(id: number): Promise<Response> { return this.call("GET", "/users/{id}".replace("{id}", String(id)), "", null); }
}

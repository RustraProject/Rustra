import { Client } from "./client";

async function verify(base: string) {
  const client = new Client(base);
  const input = JSON.stringify({ email: "typescript@example.test", name: "TypeScript" });
  const results = [
    await client.list_users("page=1&size=10"),
    await client.get_user(999),
    await client.create_user(input),
    await client.create_user(input),
    await client.get_user(1),
  ];
  const statuses = results.map(r => r.status).join(",");
  if (statuses !== "200,404,201,409,200") throw new Error(statuses);
  const error = await results[1].json();
  if (error.code !== "user_not_found") throw new Error("Missing error contract");
}

declare const process: { argv: string[] };
verify(process.argv[2]).catch(e => { throw e; });

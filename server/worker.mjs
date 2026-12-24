// Cloudflare Worker entry: the registry with its rows in a D1 database
// (binding `DB`, table from schema.sql). See README.md for deploying it.

import { handle } from "./registry.mjs";

function d1Store(db) {
  return {
    async get(key) {
      const row = await db.prepare("SELECT joined, seen, hidden, owner FROM users WHERE k = ?1").bind(key).first();
      return row && { joined: row.joined, seen: row.seen, hidden: row.hidden !== 0, owner: row.owner ?? null };
    },
    async put(key, row) {
      await db
        .prepare(
          "INSERT INTO users (k, joined, seen, hidden, owner) VALUES (?1, ?2, ?3, ?4, ?5) " +
            "ON CONFLICT(k) DO UPDATE SET joined = ?2, seen = ?3, hidden = ?4, owner = ?5",
        )
        .bind(key, row.joined, row.seen, row.hidden ? 1 : 0, row.owner)
        .run();
    },
    async lookup(keys) {
      const marks = keys.map((_, i) => `?${i + 1}`).join(", ");
      const { results } = await db.prepare(`SELECT k, joined, seen FROM users WHERE hidden = 0 AND k IN (${marks})`).bind(...keys).all();
      const users = {};
      for (const row of results) users[row.k] = [row.joined, row.seen];
      return users;
    },
  };
}

export default {
  async fetch(request, env) {
    try {
      return await handle(request, d1Store(env.DB));
    } catch (e) {
      console.error(e);
      return new Response(JSON.stringify({ error: "server error" }), { status: 500, headers: { "content-type": "application/json" } });
    }
  },
};

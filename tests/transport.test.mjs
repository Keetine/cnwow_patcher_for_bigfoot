import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import test from "node:test";
import { runInNewContext } from "node:vm";

const source = readFileSync(new URL("../src/transport.js", import.meta.url), "utf8");
const activation = "bigfoot-patch-0123456789abcdef01234567://connect";
const ticket = "a7".repeat(32);
const base = "http://127.0.0.1:57102/";

function page(responses = [], { origin = "http://bigfoot.test", denied = false } = {}) {
  const posts = [];
  const calls = [];
  let now = 0;
  const window = {
    async fetch(url, options) {
      posts.push({ url, options });
      const state = responses.shift();
      if (state == null) throw new Error("offline");
      return { ok: state !== "forbidden", json: async () => state };
    },
    __TAURI_INTERNALS__: {
      async invoke(command, args) {
        calls.push([command, { ...args }]);
        if (denied) throw new Error("denied");
      },
    },
  };
  const request = runInNewContext("(() => {\n" + source + "\nreturn request; })()", {
    window, location: { origin }, activation, ticket, port: 57102,
    performance: { now: () => now },
    setTimeout(fn, ms) { now += ms; fn(); },
    AbortSignal: { timeout: (ms) => ({ ms }) },
  });
  return { request, calls, posts, paths: () => posts.map(({ url }) => url.slice(base.length)) };
}

test("an unrelated page cannot use the controller", () => {
  const { request, calls, posts } = page([], { origin: "http://bigfoot.test.example" });
  assert.equal(request, undefined);
  assert.deepEqual([calls, posts], [[], []]);
});

test("offline status, stop and unsupported operations never invoke the launcher", async () => {
  const { request, calls, paths } = page();
  await assert.rejects(request("status"), /offline/);
  await assert.rejects(request("stop"), /offline/);
  await assert.rejects(request("open"), /未知操作/);
  assert.deepEqual(paths(), ["status", "stop"]);
  assert.deepEqual(calls, []);
});

test("cold start invokes only the fixed link and waits for a valid status", async () => {
  const { request, calls, posts, paths } = page([
    null, null, "forbidden", { running: "no" }, { running: false }, { running: true },
  ]);
  assert.deepEqual(await request("start"), { running: true });
  assert.deepEqual(calls, [["open_app_protocol", { url: activation }]]);
  assert.deepEqual(paths(), ["status", "status", "status", "status", "status", "start"]);
  for (const { url, options } of posts) {
    assert.ok(url === base + "status" || url === base + "start");
    assert.equal(options.body, ticket);
    assert.equal(options.method, "POST");
    assert.equal(options.redirect, "error");
    assert.equal(options.credentials, "omit");
    assert.ok(options.signal.ms > 0);
  }
});

test("a connected controller is reused and an already running tool is left alone", async () => {
  const { request, calls, paths } = page([
    { running: false }, { running: true }, { running: true }, { running: false },
  ]);
  assert.equal((await request("start")).running, true);
  assert.equal((await request("start")).running, true);
  assert.equal((await request("stop")).running, false);
  assert.deepEqual(paths(), ["status", "start", "status", "stop"]);
  assert.deepEqual(calls, []);
});

test("losing a start response never replays the action or relaunches the controller", async () => {
  const { request, calls, paths } = page([null, { running: false }, null]);
  await assert.rejects(request("start"), /offline/);
  assert.deepEqual(paths(), ["status", "status", "start"]);
  assert.equal(calls.length, 1);
});

test("a blocked protocol or a readiness timeout never issues start", async () => {
  for (const denied of [true, false]) {
    const { request, calls, paths } = page([], { denied });
    await assert.rejects(request("start"), denied ? /denied/ : /未响应/);
    assert.equal(calls.length, 1);
    assert.ok(paths().every((path) => path === "status"));
    assert.ok(denied ? paths().length === 1 : paths().length > 1);
  }
});

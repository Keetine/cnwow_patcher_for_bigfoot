import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { createRequire } from "node:module";
import test from "node:test";

const require = createRequire(new URL("../package.json", import.meta.url));
const { JSDOM } = require("jsdom");
const source = readFileSync(new URL("../src/ui.js", import.meta.url), "utf8");
const classic = `<div class="box classic-game-sidebar">
  <div class="box classic-game-sidebar__footer">
    <div class="box classic-game-sidebar__launch glow-launch" role="button"></div>
  </div>
</div>`;
const modern = `<div role="banner" class="box titlebar">
  <div class="box titlebar__brand" data-window-drag></div>
  <div class="box titlebar__drag" data-window-drag aria-hidden="true"></div>
  <div class="box titlebar__controls"></div>
</div>`;
const settle = () => new Promise((resolve) => setImmediate(resolve));

function page(t, path = "/index.html") {
  const dom = new JSDOM('<div id="root"></div>', {
    url: "http://bigfoot.test" + path,
    runScripts: "outside-only",
    pretendToBeVisual: true,
  });
  const { window } = dom;
  t.after(() => window.close());
  // jsdom lacks the native modal methods and real browser focus management.
  window.HTMLDialogElement.prototype.showModal = function () { this.open = true; };
  window.HTMLDialogElement.prototype.close = function () { this.open = false; };
  let tick;
  window.setInterval = (callback) => { tick = callback; };
  const { document } = window;
  const root = document.getElementById("root");
  const mount = window.eval(source);
  const calls = [];
  function install(options = {}, request = async (action) => ({ running: action === "start" })) {
    mount({
      id: "cnwow", name: "反和谐", icon: "☠", description: "上游 CN-WoW Patcher CLI",
      launcher: "bigfoot-patch.exe",
      ...options,
      request(action) {
        calls.push(action);
        return request(action);
      },
    });
  }
  return { window, document, root, install, calls, tick: () => tick() };
}

test("inline expression only runs on the main top-level page", async (t) => {
  assert.doesNotMatch(source, /<\/script/i);
  const { document, install, root, calls } = page(t, "/browser.html");
  root.innerHTML = classic;
  install();
  const frame = document.createElement("iframe");
  frame.src = "/index.html";
  document.body.append(frame);
  const nested = frame.contentWindow;
  nested.document.write('<div id="root">' + classic + '</div>');
  nested.document.close();
  assert.equal(nested.location.pathname, "/index.html");
  nested.eval(source)({ id: "cnwow", request: (action) => calls.push(action) });
  await settle();
  assert.deepEqual(calls, []);
  assert.equal(root.querySelector("button"), null);
  assert.equal(nested.document.querySelector("button"), null);
});

test("mounts once per tool and restores both switches when React replaces a layout", async (t) => {
  const { window, install, root, calls } = page(t);
  install();
  install();
  install({ id: "other", name: "工具二" });
  root.innerHTML = classic;
  await settle();
  assert.deepEqual(calls, ["status", "status"]);
  const switches = [...root.querySelectorAll(".classic-game-sidebar__footer > button")];
  assert.equal(switches.length, 2);
  assert.ok(switches[0].previousElementSibling.classList.contains("classic-game-sidebar__launch"));
  assert.equal(window.getComputedStyle(switches[0]).width, "100%");
  root.innerHTML = modern;
  await settle();
  assert.deepEqual([...root.querySelectorAll(".titlebar > button")], switches);
  assert.ok(switches[1].nextElementSibling.classList.contains("titlebar__drag"));
  assert.equal(switches[0].closest("[data-window-drag]"), null);
  assert.equal(window.getComputedStyle(switches[0]).width, "32px");
  assert.equal(window.getComputedStyle(switches[0].querySelector("span")).display, "none");
  const flavor = window.document.createElement("div");
  root.querySelector(".titlebar__drag").before(flavor);
  await settle();
  assert.ok(flavor.nextElementSibling.classList.contains("bf-tool-toggle"));
  root.firstElementChild.replaceWith(root.firstElementChild.cloneNode(true));
  await settle();
  assert.equal(root.querySelectorAll("button").length, 2);
  assert.ok(switches.every((button) => button.isConnected));
  switches[0].remove();
  await settle();
  assert.equal(root.querySelectorAll("button").length, 2);
  assert.ok(switches[0].isConnected);
  root.replaceChildren();
  await settle();
  root.innerHTML = classic;
  await settle();
  assert.equal(root.querySelectorAll("button").length, 2);
});

test("ignores unrelated markup while the sidebar is absent and resumes when it returns", async (t) => {
  const { document, root, install } = page(t);
  root.innerHTML = '<div class="box settings-titlebar__drag"></div>';
  install();
  let scans = 0;
  const evaluate = document.evaluate.bind(document);
  document.evaluate = (...args) => { scans++; return evaluate(...args); };
  root.append(document.createElement("div"));
  await settle();
  assert.equal(scans, 0);
  assert.equal(root.querySelector("button"), null);
  root.innerHTML = classic;
  await settle();
  assert.ok(scans > 0);
  assert.ok(root.querySelector(".classic-game-sidebar__footer button"));
});

test("keeps tool text inert, cancels without starting, confirms startup and stops directly", async (t) => {
  const { document, root, install, calls } = page(t);
  root.innerHTML = classic;
  install({ name: "<img>", icon: "<svg>" });
  await settle();
  const toggle = root.querySelector("button");
  toggle.click();
  const dialog = document.querySelector("dialog");
  assert.ok(dialog.open);
  assert.ok(dialog.textContent.includes("<img>"));
  assert.equal(document.querySelector("img,svg"), null);
  assert.equal(dialog.querySelector("p b"), null);
  assert.equal(dialog.querySelector("input"), null);
  dialog.querySelector("button").click();
  assert.deepEqual(calls, ["status"]);
  toggle.click();
  const ok = dialog.querySelector("button:last-child");
  assert.equal(ok.textContent, "确认");
  ok.click();
  await settle();
  assert.equal(toggle.getAttribute("aria-checked"), "true");
  toggle.click();
  await settle();
  assert.equal(dialog.open, false);
  assert.deepEqual(calls, ["status", "start", "stop"]);
  assert.equal(toggle.getAttribute("aria-checked"), "false");
});

test("an idle controller stays asleep until the user explicitly confirms startup", async (t) => {
  const { window, document, root, install, calls, tick } = page(t);
  root.innerHTML = classic;
  install({}, async (action) => {
    if (action === "status") throw new Error("offline");
    return { running: action === "start" };
  });
  await settle();
  const toggle = root.querySelector("button");
  assert.equal(toggle.querySelector("small").textContent, "已关闭");
  assert.equal(toggle.hasAttribute("data-issue"), false);
  tick();
  await settle();
  assert.deepEqual(calls, ["status"]);
  window.dispatchEvent(new window.Event("focus"));
  await settle();
  assert.deepEqual(calls, ["status", "status"]);
  toggle.click();
  const dialog = document.querySelector("dialog");
  assert.ok(dialog.open);
  assert.equal(dialog.querySelector('[role="alert"]'), null);
  assert.equal(dialog.querySelector("input"), null);
  dialog.querySelector("button").click();
  await settle();
  assert.deepEqual(calls, ["status", "status"]);
  toggle.click();
  dialog.querySelector("button:last-child").click();
  tick();
  window.dispatchEvent(new window.Event("focus"));
  toggle.click();
  await settle();
  assert.deepEqual(calls, ["status", "status", "start"]);
  assert.equal(toggle.getAttribute("aria-checked"), "true");
});

test("offers manual connection only after failed startup, retries status, and surfaces tool errors", async (t) => {
  const { document, root, install, calls, tick } = page(t);
  root.innerHTML = modern;
  let offline = true;
  install({}, async (action) => {
    if (offline) throw new Error("offline");
    return { running: false, error: action === "start" ? "启动失败" : "" };
  });
  await settle();
  const toggle = root.querySelector("button");
  toggle.click();
  const dialog = document.querySelector("dialog");
  assert.equal(dialog.querySelector("button:last-child").textContent, "确认");
  assert.equal(dialog.querySelector('[role="alert"]'), null);
  dialog.querySelector("button:last-child").click();
  await settle();
  assert.ok(dialog.textContent.includes("bigfoot-patch.exe"));
  assert.ok(dialog.textContent.includes("无需退出大脚"));
  assert.ok(dialog.textContent.includes("重新安装补丁"));
  tick();
  await settle();
  assert.deepEqual(calls, ["status", "start"]);
  offline = false;
  dialog.querySelector("button:last-child").click();
  await settle();
  assert.equal(dialog.open, false);
  toggle.click();
  assert.equal(dialog.querySelector("input"), null);
  dialog.querySelector("button:last-child").click();
  await settle();
  assert.equal(dialog.querySelector('[role="alert"]').textContent, "启动失败");
  assert.deepEqual(calls, ["status", "start", "status", "start"]);
});

test("losing contact never marks a running tool as stopped without confirmation", async (t) => {
  const { window, document, root, install, calls, tick } = page(t);
  root.innerHTML = modern;
  let offline = false;
  let active = true;
  install({}, async () => {
    if (offline) throw new Error("offline");
    return { running: active };
  });
  await settle();
  const toggle = root.querySelector("button");
  offline = true;
  tick();
  await settle();
  assert.equal(toggle.getAttribute("aria-checked"), "true");
  assert.match(toggle.title, /状态未知/);
  toggle.click();
  await settle();
  assert.equal(toggle.getAttribute("aria-checked"), "true");
  const dialog = document.querySelector("dialog");
  assert.match(dialog.textContent, /无法确认工具是否已停止/);
  dialog.querySelector("button").click();
  tick();
  await settle();
  assert.deepEqual(calls, ["status", "status", "stop"]);
  offline = false;
  active = false;
  window.dispatchEvent(new window.Event("focus"));
  await settle();
  assert.equal(toggle.getAttribute("aria-checked"), "false");
  assert.ok(toggle.title.includes("已关闭"));
  assert.deepEqual(calls, ["status", "status", "stop", "status"]);
});

test("reflects external exit and serializes delayed requests with timer and focus events", async (t) => {
  const { window, root, install, calls, tick } = page(t);
  root.innerHTML = classic;
  let finish;
  install({}, () => new Promise((resolve) => { finish = resolve; }));
  await settle();
  const toggle = root.querySelector("button");
  tick();
  window.dispatchEvent(new window.Event("focus"));
  finish({ running: true });
  await settle();
  assert.equal(toggle.getAttribute("aria-checked"), "true");
  tick();
  await settle();
  finish({ running: false });
  await settle();
  assert.equal(toggle.getAttribute("aria-checked"), "false");
  assert.deepEqual(calls, ["status", "status"]);
});

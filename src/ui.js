(function mountPatch(tool) {
  "use strict";
  if (window.top !== window || !["/", "/index.html"].includes(location.pathname)) return;
  const root = document.getElementById("root");
  const marker = "bf-local-tool-" + tool.id;
  if (!root || document.getElementById(marker)) return;

  function node(tag, text) {
    const el = document.createElement(tag);
    if (text != null) el.textContent = text;
    return el;
  }

  const style = node("style", `
    .bf-tool-toggle {
      --tone:var(--color-text-muted); display:flex; flex:none; align-items:center; gap:6px;
      padding:6px 8px; width:100%; min-width:0; cursor:pointer; border-radius:9px;
      background:transparent; border:1px solid var(--color-border); color:var(--color-text);
      font:inherit; text-align:left;
    }
    .bf-tool-toggle[aria-checked=true] { --tone:var(--color-success); border-color:var(--tone); }
    .bf-tool-toggle[data-issue] { --tone:var(--color-warning); }
    .bf-tool-toggle:hover, .bf-tool-dialog button:hover { background:var(--color-bg-hover); }
    .bf-tool-toggle > b { flex:none; color:var(--tone); font-size:17px; }
    .bf-tool-toggle > span { display:grid; min-width:0; flex:1; font-size:12px; line-height:1.35; }
    .bf-tool-toggle strong { white-space:nowrap; overflow:hidden; text-overflow:ellipsis; }
    .bf-tool-toggle small { color:var(--tone); }
    .bf-tool-toggle::after { content:""; flex:none; width:6px; height:6px; border-radius:50%; background:var(--tone); }
    .titlebar .bf-tool-toggle { position:relative; width:32px; height:32px; justify-content:center; padding:0; margin-inline:2px; }
    .titlebar .bf-tool-toggle > span { display:none; }
    .titlebar .bf-tool-toggle::after { position:absolute; right:2px; bottom:2px; }
    @media (max-width:840px) {
      .titlebar > .bf-tool-toggle { width:28px; height:28px; margin-inline:1px; }
      .titlebar > .bf-tool-toggle ~ .titlebar__drag { min-width:40px; padding-inline:8px; }
      .titlebar:has(> .bf-tool-toggle) > .titlebar__brand { flex-shrink:1; min-width:56px; }
    }
    @media (max-height:450px) {
      .classic-game-sidebar__footer > .bf-tool-toggle { padding-block:3px; }
    }
    .bf-tool-dialog {
      width:min(420px,90vw); max-height:80vh; padding:20px; border-radius:14px;
      color:var(--color-text); background:var(--color-bg); border:1px solid var(--color-border);
      box-shadow:var(--shadow-elevated); font-family:inherit; font-size:14px; line-height:1.6; overflow-wrap:anywhere;
    }
    .bf-tool-dialog::backdrop { background:rgba(0,0,0,.5); }
    .bf-tool-dialog h3 { margin:0 0 12px; }
    .bf-tool-dialog p { margin:10px 0; white-space:pre-wrap; user-select:text; }
    .bf-tool-dialog [role=alert] { color:var(--color-error); }
    .bf-tool-dialog footer { display:flex; gap:8px; justify-content:flex-end; margin-top:18px; }
    .bf-tool-dialog button {
      font:inherit; border:1px solid var(--color-border); border-radius:7px; color:inherit;
      padding:7px 14px; background:var(--color-bg-elevated); cursor:pointer;
    }
    .bf-tool-dialog button + button { background:var(--color-accent); color:white; }
    .bf-tool-dialog button + button:hover { background:var(--color-accent-hover); }
    .bf-tool-toggle:disabled { cursor:default; opacity:.55; }
  `);
  style.id = marker;
  document.head.append(style);

  const toggle = node("button");
  toggle.type = "button";
  toggle.className = "bf-tool-toggle";
  toggle.dataset.tool = tool.id;
  toggle.setAttribute("role", "switch");
  const copy = node("span");
  const status = node("small");
  copy.append(node("strong", tool.name), status);
  toggle.append(node("b", tool.icon), copy);
  const dialog = node("dialog");
  dialog.className = "bf-tool-dialog";
  document.body.append(dialog);

  let running = false;
  let connected = false;
  let error = "";
  let operation = null;

  function render(label) {
    if (status.textContent !== label) status.textContent = label;
    toggle.setAttribute("aria-label", tool.name + " · " + label);
    toggle.setAttribute("aria-checked", String(running));
    toggle.toggleAttribute("data-issue", Boolean(error));
    toggle.title = [tool.name + " · " + label, tool.description, error].filter(Boolean).join("\n");
  }

  function prompt(start) {
    const title = (start ? "开启" : "") + tool.name;
    dialog.setAttribute("aria-label", title);
    dialog.replaceChildren(node("h3", title));
    if (error) {
      const message = node("p", error);
      message.setAttribute("role", "alert");
      dialog.append(message);
    }
    const actions = node("footer");
    const cancel = node("button", start ? "取消" : "关闭");
    cancel.onclick = () => dialog.close();
    actions.append(cancel);
    if (start || !connected) {
      const ok = node("button", start ? "确认" : "重新连接");
      if (start && tool.description) dialog.append(node("p", tool.description));
      ok.onclick = () => {
        dialog.close();
        request(start ? "start" : "status", true);
      };
      actions.append(ok);
    }
    dialog.append(actions);
    dialog.showModal();
  }

  // 轮询与启停共用一个请求，防止较早发出的状态覆盖新结果。
  function request(action, manual = false) {
    if (operation || dialog.open) return;
    if (manual) {
      toggle.disabled = true;
      render("处理中…");
    }
    operation = Promise.resolve().then(() => tool.request(action)).then((result) => {
      running = result.running;
      connected = true;
      error = result.error || "";
    }).catch(() => {
      // 未唤起补丁时默认关闭。断开连接不能证明已启动的工具已停止。
      connected = false;
      if (manual || running) {
        error = (running ? "无法确认工具是否已停止。" : "未能连接到本地补丁。")
          + "请双击大脚同目录下的“" + tool.launcher + "”后重试，无需退出大脚。如果仍无法连接，请重新安装补丁。";
      }
    }).finally(() => {
      operation = null;
      toggle.disabled = false;
      if (error) render(connected ? "运行异常" : running ? "状态未知" : "连接失败");
      else render(running ? "运行中" : "已关闭");
      if (manual && error) prompt(false);
    });
  }

  toggle.onclick = async () => {
    if (operation) await operation;
    if (dialog.open || operation) return;
    if (running) request("stop", true);
    else prompt(true);
  };

  function find(path) {
    return document.evaluate(path, root, null, XPathResult.FIRST_ORDERED_NODE_TYPE, null).singleNodeValue;
  }

  // 经典全屏页没有侧栏。只在锚点重新出现或按钮被移除时重新定位。
  const anchors = ".classic-game-sidebar__footer, .titlebar__drag";
  function affectsPlacement(record) {
    return [...record.removedNodes].includes(toggle) || [...record.addedNodes].some((el) =>
      el.nodeType === 1 && (el.matches(anchors) || el.querySelector(anchors)));
  }
  let before = null;
  function place(records) {
    const next = toggle.nextElementSibling;
    if (toggle.isConnected && (next === before || next?.classList.contains("bf-tool-toggle"))) return;
    if (!toggle.isConnected && records && !records.some(affectsPlacement)) return;
    const footer = find(".//div[contains(concat(' ',normalize-space(@class),' '),' classic-game-sidebar__footer ')]");
    before = footer ? null : find(".//div[@role='banner']/div[contains(concat(' ',normalize-space(@class),' '),' titlebar__drag ')]");
    const parent = footer || before?.parentElement;
    if (!parent) {
      toggle.remove();
      return;
    }
    for (const other of parent.querySelectorAll(":scope > .bf-tool-toggle")) {
      if (other !== toggle && other.dataset.tool === tool.id) other.remove();
    }
    parent.insertBefore(toggle, before);
  }
  new MutationObserver(place).observe(root, { childList: true, subtree: true });
  place();
  render("已关闭");
  request("status");
  window.addEventListener("focus", () => request("status"));
  window.setInterval(() => {
    if (!document.hidden && connected && running) request("status");
  }, 2500);
})

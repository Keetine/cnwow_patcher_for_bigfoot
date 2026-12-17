if (!["http://bigfoot.test", "https://bigfoot.test"].includes(location.origin)) return;
const send = window.fetch.bind(window);
async function post(action, timeout = 4000) {
  const response = await send("http://127.0.0.1:" + port + "/" + action, {
    method: "POST",
    body: ticket,
    mode: "cors",
    credentials: "omit",
    redirect: "error",
    referrerPolicy: "no-referrer",
    signal: AbortSignal.timeout(timeout),
  });
  if (!response.ok) throw new Error("本机补丁不可用");
  const state = await response.json();
  if (typeof state.running !== "boolean") throw new Error("补丁响应错误");
  return state;
}

async function request(action) {
  if (action === "status") return post("status", 1000);
  if (action === "stop") return post("stop");
  if (action !== "start") throw new Error("未知操作");

  // Only a confirmed start can wake the controller. Never replay a start
  // after an ambiguous response, or put the HTTP ticket in a URI.
  let state;
  try {
    state = await post("status", 600);
  } catch {
    await window.__TAURI_INTERNALS__.invoke("open_app_protocol", { url: activation });
    const deadline = performance.now() + 6000;
    do {
      await new Promise(resolve => setTimeout(resolve, 120));
      try {
        state = await post("status", 650);
        break;
      } catch {
        // Windows has accepted the link, but the controller may still be starting.
      }
    } while (performance.now() < deadline);
    if (!state) throw new Error("本机补丁未响应");
  }
  return state.running ? state : post("start");
}

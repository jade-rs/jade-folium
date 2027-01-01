// The page's side of the worker, and what every part of the page shares.
export const $ = (id) => document.getElementById(id);
export const status = (message = "") => { $("status").textContent = message; };
export const pagesText = (pages) => pages.map((page) => page + 1).join("、");

let worker;
let calls = new Map();
let next = 0;
// What a new worker needs to get back to the document as it is: the file, the font, the edits.
let file;
let font;
let edits = [];

function start() {
  const created = new Worker("worker.js", { type: "module" });
  const stop = (message) => {
    created.terminate();
    if (worker === created) worker = undefined;
    for (const { reject } of calls.values()) reject(new Error(message));
    calls.clear();
  };
  created.onmessage = ({ data }) => {
    const waiting = calls.get(data.id);
    calls.delete(data.id);
    if (data.error) waiting?.reject(new Error(data.error));
    else waiting?.resolve(data.result);
    if (data.fatal) stop(data.error);
  };
  created.onerror = () => stop("PDF エンジンを読み込めません");
  return created;
}

function send(command, argument, transfer = []) {
  return new Promise((resolve, reject) => {
    calls.set(++next, { resolve, reject });
    worker.postMessage({ id: next, command, argument }, transfer);
  });
}

export function call(command, argument, transfer) {
  if (!worker) {
    worker = start();
    // Messages are handled in order, so these finish before the call.
    const lost = () => {};
    if (font) send("font", font).catch(lost);
    if (file && command !== "open") {
      send("open", file).catch(lost);
      for (const edit of edits) send("change", edit).catch(lost);
    }
  }
  return send(command, argument, transfer);
}

export async function openFile(bytes) {
  const state = await call("open", bytes);
  file = bytes;
  edits = [];
  return state;
}

// Change the document. `name` is a command of the worker's `changes`.
export async function change(name, argument) {
  const edit = { name, argument };
  const result = await call("change", edit);
  edits.push(edit);
  return result;
}

export async function useFont(bytes) {
  await call("font", bytes);
  font = bytes;
}

// The system's Japanese fonts, the nearest to what the desktop version uses first.
const INSTALLED = ["HiraginoSans-W3", "HiraKakuProN-W3", "YuGothic-Regular", "YuGothic-Medium",
  "Meiryo", "MS-Gothic", "NotoSansCJKjp-Regular", "NotoSansJP-Regular", "IPAexGothic"];

// Looks in the files of this site, then in the system if the browser can ask for its fonts.
async function findFont() {
  try {
    const bundled = await (await fetch("assets/japanese.font")).arrayBuffer();
    if (bundled.byteLength) {
      await useFont(new Uint8Array(bundled));
      return true;
    }
    const found = await globalThis.queryLocalFonts?.({ postscriptNames: INSTALLED }) ?? [];
    const rank = ({ postscriptName }) => INSTALLED.indexOf(postscriptName);
    for (const local of found.sort((a, b) => rank(a) - rank(b))) {
      try {
        await useFont(new Uint8Array(await (await local.blob()).arrayBuffer()));
        return true;
      } catch { /* Try the next one. */ }
    }
  } catch { /* Not allowed. The person can choose a file. */ }
  return false;
}

// Do something that sets `text`. Japanese may need a font that neither the PDF nor the engine has.
export async function withFont(text, work) {
  try {
    return await work();
  } catch (error) {
    if (font || !/[^\x00-\xff]/.test(text)) throw error;
    if (await findFont()) return work();
    $("font").hidden = false;
    $("font").scrollIntoView({ block: "nearest" });
    throw new Error("この文字を入れるには、日本語のフォントを選んでください");
  }
}

// Keep the panel still while the document changes or a file is made.
export async function busy(message, work) {
  status(message);
  $("panel").inert = true;
  try {
    status(await work() ?? "");
    return true;
  } catch (error) {
    status(error.message);
    return false;
  } finally {
    $("panel").inert = false;
  }
}

export function download(bytes, name, type = "application/pdf") {
  const link = document.createElement("a");
  link.href = URL.createObjectURL(new Blob([bytes], { type }));
  link.download = name;
  link.click();
  setTimeout(() => URL.revokeObjectURL(link.href), 60_000);
}

export const element = (tag, props = {}, ...children) => {
  const made = Object.assign(document.createElement(tag), props);
  made.append(...children);
  return made;
};

// A file input shown as a button. `use` gets the bytes and the name of the chosen file.
export function onFile(input, use) {
  input.onchange = async () => {
    const [chosen] = input.files;
    input.value = "";
    if (chosen) use(new Uint8Array(await chosen.arrayBuffer()), chosen.name);
  };
}
